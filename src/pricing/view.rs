use super::*;
use crate::style::*;
use gpui::{Div, FontWeight, MouseButton, MouseDownEvent, div, prelude::*, px, rgb, uniform_list};
use std::ops::Range;

impl Workspace {
    pub(crate) fn pricing_page(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let list = self.price_list(p, width, cx);
        let panel = match &self.prices.screen {
            Screen::List => return list,
            Screen::Edit(draft) => self.price_edit(draft, p, cx),
            Screen::Delete(id) => self.price_delete(id, p, cx),
            Screen::Import(items) | Screen::Review(items) => {
                return self.price_import(items, p, cx);
            }
        };
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .child(list)
            .child(
                col()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000088))
                    .child(
                        col()
                            .occlude()
                            .w(gpui::relative(0.95))
                            .max_w(px(650.))
                            .h(gpui::relative(0.95))
                            .max_h(px(if matches!(self.prices.screen, Screen::Delete(_)) {
                                290.
                            } else {
                                552.
                            }))
                            .rounded_xl()
                            .shadow_lg()
                            .overflow_hidden()
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.line))
                            .child(panel),
                    ),
            )
    }

    pub(super) fn price_field(
        &self,
        field: Field,
        line: &Line,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let active = self.prices.focus == Some(field);
        let blank = line.query.is_empty();
        row().flex_1().min_w_0().child(
            row()
                .id(format!(
                    "price-{}",
                    match field {
                        Field::Search => 0,
                        Field::Model => 1,
                        Field::Rate(i) => i + 2,
                        Field::Tokens(i) => i + 6,
                    }
                ))
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .cursor_text()
                .when(active, |el| {
                    el.child(self.line_field(line, hint, p, cx).h(px(32.)))
                })
                .when(!active, |el| {
                    el.px(px(9.))
                        .gap(px(6.))
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.bg))
                        .hover(move |s| s.border_color(rgb(p.muted)))
                        .when(field == Field::Search, |el| {
                            el.child(icon(SEARCH, 14., p.muted))
                        })
                        .child(
                            text(
                                if blank { hint } else { &line.query },
                                13.,
                                if blank { p.muted } else { p.text },
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                        window.focus(&ui.focus, cx);
                        if ui.prices.focus != Some(field) {
                            ui.preedit.clear();
                            ui.prices.select(field);
                            if let Some(line) = ui.prices.active() {
                                line.press(e.position);
                            }
                            cx.notify();
                        }
                    }),
                ),
        )
    }

    pub(super) fn price_labels(&self) -> [&'static str; 4] {
        [
            self.t("输入", "Input"),
            self.t("输出", "Output"),
            self.t("缓存读", "Read"),
            self.t("缓存写", "Write"),
        ]
    }

    fn price_header(&self, p: Theme) -> Div {
        row()
            .h(px(34.))
            .flex_none()
            .px(px(12.))
            .bg(rgb(p.rail))
            .gap(px(8.))
            .child(
                text(self.t("模型 ID", "Model ID"), 12., p.sub)
                    .w(gpui::relative(0.32))
                    .flex_none(),
            )
            .children(
                self.price_labels()
                    .map(|label| text(label, 12., p.sub).flex_1().text_right()),
            )
            .child(
                text(self.t("操作", "Action"), 12., p.sub)
                    .w(px(90.))
                    .flex_none()
                    .text_center(),
            )
    }

    pub(super) fn candidate_select(
        &self,
        target: &str,
        options: &Candidates,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = target.to_owned();
        let opened = self.prices.picking.as_deref() == Some(target);
        let selected = options.chosen().1.label(&options.chosen().0);
        let button = row()
            .id(format!("price-options-{target}"))
            .gap(px(6.))
            .h(px(28.))
            .px(px(7.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.bg))
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(
                text(
                    format!(
                        "{}: {selected}",
                        if options.expired() {
                            self.t("已过期", "Expired")
                        } else {
                            self.t("候选", "From")
                        }
                    ),
                    11.,
                    p.blue,
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .child(icon(DOWN, 12., p.blue))
            .tooltip(p.tip(format!(
                "{} · {selected}",
                self.t("候选价格，尚未计费", "Suggestion, not yet applied")
            )))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, _, cx| {
                    ui.prices.focus = None;
                    ui.prices.picking = (!opened).then(|| id.clone());
                    cx.notify();
                }),
            );
        let mut host = col().flex_1().min_w_0().relative().child(button);
        if opened {
            let menu = col()
                .id("candidate-menu")
                .occlude()
                .w(px(300.))
                .rounded_md()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .shadow_lg()
                .p(px(4.))
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.prices.picking = None;
                    cx.notify();
                }))
                .children(
                    options
                        .items
                        .iter()
                        .enumerate()
                        .map(|(i, (source, rates))| {
                            let key = target.to_owned();
                            col()
                                .id(("candidate-price", i))
                                .rounded_md()
                                .p(px(7.))
                                .gap(px(3.))
                                .cursor_pointer()
                                .when(i == options.selected, |el| el.bg(rgb(p.active)))
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .child(text(rates.label(source), 12., p.text).truncate())
                                .child(text(rates.labels().join("  /  "), 11., p.sub).truncate())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(options) = ui.prices.candidates.get_mut(&key) {
                                        options.selected = i;
                                    }
                                    ui.prices.picking = None;
                                    cx.notify();
                                }))
                        }),
                );
            host = host.child(
                div().absolute().left_0().bottom_0().child(
                    gpui::deferred(
                        gpui::anchored()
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

    fn price_title(&self, title: &str, description: &str, p: Theme, cx: &Context<Self>) -> Div {
        col()
            .px(px(22.))
            .py(px(12.))
            .gap(px(6.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        text(title, 16., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .child(
                        p.icon_button("close-price-editor", CROSS)
                            .tooltip(p.tip("Esc"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.preedit.clear();
                                ui.prices.close_screen();
                                cx.notify();
                            })),
                    ),
            )
            .child(text(description, 12., p.sub))
    }

    fn price_footer(&self, label: &'static str, p: Theme, cx: &Context<Self>) -> Div {
        row()
            .gap(px(10.))
            .px(px(36.))
            .py(px(14.))
            .flex_none()
            .border_t_1()
            .border_color(rgb(p.line))
            .child(div().flex_1())
            .child(
                p.button("price-cancel", self.t("取消", "Cancel"))
                    .tooltip(p.tip("Esc"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.preedit.clear();
                        ui.prices.close_screen();
                        cx.notify();
                    })),
            )
            .child(
                p.primary("price-accept")
                    .when(matches!(self.prices.screen, Screen::Delete(_)), |el| {
                        el.bg(rgb(p.red)).text_color(rgb(p.bg))
                    })
                    .h(px(32.))
                    .text_size(px(13.))
                    .child(label)
                    .tooltip(p.tip("Enter"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.preedit.clear();
                        ui.commit_price(cx);
                    })),
            )
    }

    fn price_edit(&self, d: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let title = if d.suggested.is_some() {
            self.t("确认候选价格", "Review suggested price")
        } else if d.original.is_some() {
            self.t("编辑价格与试算", "Edit price & estimate")
        } else {
            self.t("新增模型价格", "Add model price")
        };
        let mut form = col()
            .id("price-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(36.))
            .py(px(10.))
            .gap(px(7.))
            .child(
                row()
                    .gap(px(10.))
                    .flex_none()
                    .child(text(self.t("模型 ID", "Model ID"), 13., p.text).w(px(106.)))
                    .child(if d.original.is_some() || d.suggested.is_some() {
                        text(&d.model.query, 13., p.sub)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .p(px(8.))
                            .rounded_md()
                            .bg(rgb(p.rail))
                    } else {
                        self.price_field(
                            Field::Model,
                            &d.model,
                            self.t("完整 ID，区分大小写", "Exact ID, case sensitive"),
                            p,
                            cx,
                        )
                    }),
            )
            .when_some(d.suggested.as_ref(), |el, id| {
                el.child(
                    text(
                        format!("{}: {id}", self.t("候选来源", "Suggested from")),
                        12.,
                        p.blue,
                    )
                    .id("quote-origin")
                    .truncate()
                    .flex_none()
                    .tooltip(p.tip(id.clone())),
                )
                .when_some(self.prefs.pricing.0.get(&d.model.query), |el, old| {
                    el.child(text(
                        format!(
                            "{}: {}",
                            self.t("当前单价", "Current"),
                            old.labels().join(" / ")
                        ),
                        12.,
                        p.sub,
                    ))
                })
                .when(
                    d.baseline.as_ref().is_some_and(|r| r.source.is_some()),
                    |el| {
                        let note = if d.baseline.as_ref().is_some_and(|r| r.omitted != 0) {
                            self.t(
                                "* 未报价，沿用原价或 0。修改单价后标为手动。",
                                "* Not quoted: retained or zero. Edits become manual.",
                            )
                        } else {
                            self.t("修改单价后标为手动。", "Edited rates become manual.")
                        };
                        el.child(text(note, 12., p.muted))
                    },
                )
            })
            .child(
                row()
                    .mt(px(4.))
                    .gap(px(10.))
                    .flex_none()
                    .child(text(self.t("计费项", "Category"), 12., p.muted).w(px(106.)))
                    .child(
                        text(self.t("美元 / 百万 Token", "USD / 1M tokens"), 12., p.muted).flex_1(),
                    )
                    .child(
                        text(self.t("试算 Token 数", "Test token count"), 12., p.muted).flex_1(),
                    ),
            );
        for (i, label) in self.price_labels().into_iter().enumerate() {
            let name = if i == 0 {
                self.t("未缓存输入", "Uncached input")
            } else {
                label
            };
            let omitted = d
                .baseline
                .as_ref()
                .is_some_and(|r| r.omitted & (1 << i) != 0);
            form = form.child(
                row()
                    .gap(px(10.))
                    .flex_none()
                    .child(
                        text(
                            if omitted {
                                format!("{name} *")
                            } else {
                                name.into()
                            },
                            13.,
                            if omitted { p.accent } else { p.sub },
                        )
                        .w(px(106.)),
                    )
                    .child(self.price_field(
                        Field::Rate(i),
                        &d.rates[i],
                        self.t("必填", "Required"),
                        p,
                        cx,
                    ))
                    .child(self.price_field(Field::Tokens(i), &d.tokens[i], "0", p, cx)),
            );
        }
        let estimate = d.estimate();
        let invalid_tokens = d.rates().is_some() && estimate.is_none();
        let error = self.prices.error.as_deref().or_else(|| {
            invalid_tokens.then(|| {
                self.t(
                    "Token 数需为非负整数",
                    "Token counts must be nonnegative integers",
                )
            })
        });
        let result = row()
            .gap(px(10.))
            .flex_none()
            .py(px(9.))
            .px(px(36.))
            .bg(rgb(p.rail))
            .child(
                text(
                    error.unwrap_or(self.t("预估费用", "Estimate")),
                    13.,
                    if error.is_some() { p.red } else { p.sub },
                )
                .flex_1()
                .min_w_0(),
            )
            .child(
                text(
                    estimate.map_or_else(|| "—".into(), Pricing::format_usd_e14),
                    15.,
                    p.accent,
                )
                .font_family(crate::platform::CODE_FONT)
                .font_weight(FontWeight::SEMIBOLD),
            );
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.price_title(
                title,
                self.t(
                    "输入不含缓存。单价最多 8 位小数；试算数量仅用于本次计算，不会保存。",
                    "Exclude cache tokens from input. Up to 8 decimals. Test counts are not saved.",
                ),
                p,
                cx,
            ))
            .child(form)
            .child(result)
            .child(self.price_footer(self.t("保存价格", "Save price"), p, cx))
    }

    fn price_delete(&self, id: &str, p: Theme, cx: &Context<Self>) -> Div {
        col().flex_1().min_h_0().min_w_0()
            .child(self.price_title(self.t("删除该模型的价格？","Delete this model price?"),
                self.t("只删除本地价格，不更改供应商配置。已发现的模型会重新显示为缺价。","Only the local price will be removed. Provider models will be listed as missing."),p,cx))
            .child(col().flex_1().px(px(24.)).py(px(16.)).gap(px(8.))
                .child(text(id,15.,p.text).truncate().id("delete-price-id").tooltip(p.tip(format!("{}: {id}",self.t("模型 ID","Model ID")))))
                .when_some(self.prefs.pricing.0.get(id),|el,r|el.child(text(format!("USD / 1M  ·  {}",r.labels().join("  /  ")),12.,p.sub))))
            .child(self.price_footer(self.t("确认删除","Delete"),p,cx))
    }

    fn price_import(&self, items: &[(String, Rates)], p: Theme, cx: &Context<Self>) -> Div {
        let replaced = items
            .iter()
            .filter(|(id, _)| self.prefs.pricing.0.contains_key(id))
            .count();
        let caption = format!(
            "{} {}  ·  {} {}  ·  USD / 1M",
            self.t("新增", "New"),
            items.len() - replaced,
            self.t("覆盖", "Replace"),
            replaced
        );
        let count = items.len();
        let list = uniform_list(
            "price-preview",
            count,
            cx.processor(move |ui, range: Range<usize>, _, _| {
                let (Screen::Import(rows) | Screen::Review(rows)) = &ui.prices.screen else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| rows.get(i))
                    .map(|(id, rates)| {
                        let old = ui.prefs.pricing.0.get(id);
                        let mut description = if matches!(ui.prices.screen, Screen::Review(_)) {
                            ui.prices
                                .candidates
                                .get(id)
                                .map(|entry| {
                                    format!(
                                        "{}: {}",
                                        ui.t("候选来源", "From"),
                                        rates.label(&entry.chosen().0)
                                    )
                                })
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        if let Some(old) = old {
                            description = format!(
                                "{}: {}    {}",
                                ui.t("原价", "Old"),
                                old.labels().join(" / "),
                                description
                            );
                        }
                        col()
                            .w_full()
                            .h(px(54.))
                            .justify_center()
                            .gap(px(2.))
                            .px(px(12.))
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .child(
                                row()
                                    .w_full()
                                    .gap(px(8.))
                                    .child(
                                        text(id, 13., p.text)
                                            .w(gpui::relative(0.32))
                                            .flex_none()
                                            .truncate(),
                                    )
                                    .children(rates.labels().into_iter().enumerate().map(
                                        |(i, v)| {
                                            let inherited = rates.omitted & (1 << i) != 0;
                                            let value =
                                                format!("${v}{}", if inherited { "*" } else { "" });
                                            text(
                                                &value,
                                                13.,
                                                if inherited { p.accent } else { p.sub },
                                            )
                                            .id(format!("preview-amount-{id}-{i}"))
                                            .tooltip(p.tip(value))
                                            .font_family(crate::platform::CODE_FONT)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_right()
                                        },
                                    ))
                                    .child(
                                        text(
                                            if old.is_some() {
                                                ui.t("覆盖", "Replace")
                                            } else {
                                                ui.t("新增", "New")
                                            },
                                            12.,
                                            if old.is_some() { p.accent } else { p.green },
                                        )
                                        .w(px(90.))
                                        .flex_none()
                                        .text_center(),
                                    ),
                            )
                            .child(
                                text(&description, 11., p.muted)
                                    .truncate()
                                    .id(format!("preview-rate-{id}"))
                                    .tooltip(p.tip(description)),
                            )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                self.price_title(
                    if matches!(self.prices.screen, Screen::Review(_)) {
                        self.t("候选确认", "Review suggestions")
                    } else {
                        self.t("导入预览", "Import preview")
                    },
                    if items.iter().any(|(_,rate)|rate.source.is_some()) {
                        self.t(
                            "仅更新下列模型。* 表示未报价，沿用原价，无原价按 0；请核对来源。",
                            "Only these models will change. * Not quoted: retain current rate or start at zero.",
                        )
                    } else {
                        self.t(
                            "按完整 ID 新增或覆盖本地价格，其他模型不受影响。",
                            "Apply these exact IDs only. Other prices are unchanged.",
                        )
                    },
                    p,
                    cx,
                )
                .child(text(caption, 13., p.text))
                .when_some(self.prices.error.as_ref(), |el, msg| {
                    el.child(text(msg, 12., p.red))
                }),
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .px(px(36.))
                    .py(px(14.))
                    .child(self.price_header(p))
                    .child(list),
            )
            .child(self.price_footer(self.t("确认应用", "Apply prices"), p, cx))
    }
}
