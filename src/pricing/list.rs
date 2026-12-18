use super::{icons::*, sync::Scope, *};
use crate::style::*;
use gpui::{Div, FontWeight, MouseButton, div, prelude::*, px, rgb, rgba, uniform_list};
use std::ops::Range;

#[derive(Clone, Copy)]
enum Entry {
    Saved(usize),
    Missing(usize),
    Offer(usize),
    Heading(Filter, usize),
}

impl Rates {
    fn source_label(&self, lang: Language) -> &'static str {
        if self.builtin {
            lang.t("内置", "Built-in")
        } else {
            self.source
                .map(|feed| feed.name())
                .unwrap_or(lang.t("手动", "Manual"))
        }
    }

    fn attribution(&self, lang: Language) -> String {
        let mut description = self.source_label(lang).to_owned();
        if !self.source_id.is_empty() {
            description.push_str(&format!("  ·  {}", self.source_id));
        }
        if let Some(ms) = self.synced_at_ms
            && let Ok(ts) = jiff::Timestamp::from_millisecond(ms)
        {
            description.push_str(&format!(
                "\n{}  {}",
                lang.t("报价时间", "Fetched"),
                ts.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M:%S")
            ));
        }
        if self.builtin {
            description.push_str(lang.t(
                "\n离线参考价，非实时报价。",
                "\nOffline reference, not a live quote.",
            ));
        }
        if self.omitted != 0 {
            let names = [
                lang.t("输入", "Input"),
                lang.t("输出", "Output"),
                lang.t("缓存读", "Cache read"),
                lang.t("缓存写", "Cache write"),
            ];
            let missing = names
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (self.omitted & (1 << i) != 0).then_some(*s))
                .collect::<Vec<_>>()
                .join(", ");
            description.push_str(&format!(
                "\n{}: {missing}",
                lang.t("未报价，沿用原价或 0", "Not quoted, retained or zero")
            ));
        }
        description
    }
}

fn columns(compact: bool) -> Div {
    row()
        .w_full()
        .px(px(if compact { 4. } else { 10. }))
        .gap(px(if compact { 4. } else { 10. }))
}

fn name_width(compact: bool) -> gpui::DefiniteLength {
    gpui::relative(if compact { 0.33 } else { 0.44 })
}

impl Workspace {
    fn saved_header(&self, compact: bool, p: Theme) -> Div {
        let labels = if compact {
            [
                self.t("输入", "In"),
                self.t("输出", "Out"),
                self.t("命中", "Hit"),
                self.t("写入", "Write"),
            ]
        } else {
            [
                self.t("输入", "Input"),
                self.t("输出", "Output"),
                self.t("缓存命中", "Cache hit"),
                self.t("缓存写入", "Cache write"),
            ]
        };
        let label = |v: &'static str| {
            text(v, 12., p.sub)
                .font_weight(FontWeight::MEDIUM)
                .text_center()
                .truncate()
        };
        columns(compact)
            .h(px(34.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                label(self.t("模型", "Model"))
                    .w(name_width(compact))
                    .flex_none(),
            )
            .when(!compact, |el| {
                el.child(label(self.t("来源", "Source")).w(px(106.)).flex_none())
            })
            .children(labels.map(|l| label(l).flex_1().min_w_0()))
            .child(
                label(self.t("操作", "Actions"))
                    .when(!compact, |el| el.ml(px(26.)))
                    .w(px(if compact { 86. } else { 96. }))
                    .flex_none(),
            )
    }

    fn sync_row_action(
        &self,
        id: &str,
        offer: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let pending = self.prices.online.pending.as_deref();
        let active = matches!(pending, Some(Scope::Row(t)) if t==id);
        let disabled = !active && (pending.is_some() || self.prices.scanning.is_some());
        let target = id.to_owned();
        p.icon_button(
            format!("price-sync-{offer}-{id}"),
            if active { CROSS } else { REFRESH },
        )
        .tooltip(p.tip(if active {
            self.t("取消同步  Esc", "Cancel sync  Esc")
        } else {
            self.t("同步远程价格", "Sync remote price")
        }))
        .when(active, |el| el.bg(rgb(p.active)))
        .when(disabled, |el| el.opacity(0.38).cursor_default())
        .when(!disabled, |el| {
            el.on_click(cx.listener(move |ui, _, _, cx| {
                if active {
                    ui.prices.online.pending = None;
                    cx.notify();
                } else {
                    ui.sync_prices(Scope::Row(target.clone()), cx);
                }
            }))
        })
    }

    fn saved_row(&self, model: &Model, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let id = &model.id;
        let Some(rates) = model.rates.as_ref() else {
            return div();
        };
        let tooltip = rates.attribution(self.lang());
        let provenance = if rates.source_id.is_empty() || rates.source_id == *id {
            String::new()
        } else {
            format!("{}: {}", self.t("源 ID", "Source ID"), rates.source_id)
        };
        let label = rates.source_label(self.lang());
        let detail = if compact {
            if provenance.is_empty() {
                label.into()
            } else {
                format!("{label} · {provenance}")
            }
        } else {
            provenance
        };
        let source_color = if rates.builtin {
            p.muted
        } else {
            match rates.source {
                Some(sync::Feed::LiteLLM) => p.green,
                Some(sync::Feed::OpenRouter) => p.blue,
                None => p.accent,
            }
        };
        let identity = row()
            .id(format!("price-detail-{id}"))
            .w(name_width(compact))
            .flex_none()
            .gap(px(10.))
            .child(model_icon(id, p))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        text(id, 14., p.text)
                            .font_weight(FontWeight::MEDIUM)
                            .truncate(),
                    )
                    .when(!detail.is_empty(), |el| {
                        el.child(text(&detail, 12., p.muted).truncate())
                    }),
            )
            .tooltip(p.tip(format!(
                "{id}\n{tooltip}{}",
                if model.source.is_empty() {
                    String::new()
                } else {
                    format!("\n{}", model.source)
                }
            )));
        let mut entry = columns(compact).child(identity).when(!compact, |el| {
            el.child(
                row().w(px(106.)).flex_none().justify_center().child(
                    row()
                        .id(format!("price-feed-{id}"))
                        .gap(px(6.))
                        .px(px(10.))
                        .h(px(26.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgba(p.text << 8 | 0x0b))
                        .child(dot(source_color).size(px(6.)))
                        .child(text(label, 12., p.sub).truncate())
                        .tooltip(p.tip(tooltip)),
                ),
            )
        });
        for (i, value) in rates.labels().into_iter().enumerate() {
            let inherited = rates.omitted & (1 << i) != 0;
            let color = if inherited {
                p.accent
            } else if value == "0" {
                p.muted
            } else {
                p.text
            };
            let hint = if inherited {
                self.t(
                    "（未报价，沿用原价或 0）",
                    " (not quoted, retained or zero)",
                )
            } else {
                ""
            };
            entry = entry.child(
                text(format!("${value}"), if compact { 12. } else { 14. }, color)
                    .id(format!("price-rate-{i}-{id}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(crate::platform::CODE_FONT)
                    .font_weight(FontWeight::MEDIUM)
                    .text_right()
                    .tooltip(p.tip(format!("{}: ${value}{hint}", self.price_labels()[i]))),
            );
        }
        let edit = id.clone();
        let delete = id.clone();
        let actions = row()
            .when(!compact, |el| el.ml(px(26.)))
            .w(px(if compact { 86. } else { 96. }))
            .flex_none()
            .justify_between()
            .child(self.sync_row_action(id, false, p, cx))
            .child(
                p.icon_button(format!("price-edit-{id}"), PEN)
                    .tooltip(p.tip(self.t("编辑价格与试算", "Edit price and estimate cost")))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.preedit.clear();
                        ui.prices.open_draft(
                            edit.clone(),
                            ui.prefs.pricing.0.get(&edit).cloned(),
                            false,
                        );
                        cx.notify();
                    })),
            )
            .child(
                p.icon_button(format!("price-remove-{id}"), TRASH)
                    .tooltip(p.tip(self.t("删除价格", "Delete price")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.prices.close_screen();
                        ui.prices.screen = Screen::Delete(delete.clone());
                        ui.preedit.clear();
                        cx.notify();
                    })),
            );
        entry
            .h(px(62.))
            .border_b_1()
            .border_color(rgb(p.line))
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(actions)
    }

    fn missing_row(&self, model: &Model, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let id = &model.id;
        let not_found = self.prices.unmatched.binary_search(id).is_ok();
        let action = id.clone();
        let help = self.t(
            "添加或同步价格前，用量计入未定价 Token。",
            "Tokens stay unpriced until a price is added or synced.",
        );
        let note = if model.source.is_empty() {
            help.into()
        } else {
            format!("{}  ·  {help}", model.source)
        };
        let state = if not_found {
            self.t("未匹配", "Unmatched")
        } else {
            self.t("缺失", "Missing")
        };
        row().w_full().h(px(62.)).py(px(3.)).child(
            columns(compact)
                .h_full()
                .rounded_lg()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.rail))
                .child(model_icon(id, p))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .id(format!("missing-model-{id}"))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(text(id, 14., p.text).truncate().min_w_0())
                                .child(p.badge(state).text_color(rgb(p.accent)).bg(rgb(p.active))),
                        )
                        .child(text(&note, 12., p.muted).truncate())
                        .tooltip(p.tip(format!("{id}\n{note}"))),
                )
                .child(self.sync_row_action(id, false, p, cx))
                .child(
                    p.button(format!("price-add-{id}"), "")
                        .child(icon(ADD, 14., p.accent))
                        .child(self.t("添加价格", "Add price"))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            window.focus(&ui.focus, cx);
                            ui.preedit.clear();
                            ui.prices.open_draft(action.clone(), None, false);
                            cx.notify();
                        })),
                ),
        )
    }

    fn offer_row(&self, model: &Model, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let id = &model.id;
        let Some(options) = self.prices.candidates.get(id) else {
            return div();
        };
        let rate = &options.chosen().1;
        let summary = self
            .price_labels()
            .into_iter()
            .zip(rate.labels())
            .enumerate()
            .map(|(i, (label, v))| {
                format!(
                    "{label} ${v}{}",
                    if rate.omitted & (1 << i) != 0 {
                        "*"
                    } else {
                        ""
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("  ·  ");
        let action = id.clone();
        let expired = options.expired();
        row().w_full().h(px(62.)).py(px(2.)).child(
            columns(compact)
                .h_full()
                .border_1()
                .border_color(rgb(p.line))
                .rounded_lg()
                .bg(rgb(p.rail))
                .child(model_icon(id, p))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    text(id, 13., p.text)
                                        .id(format!("offer-id-{id}"))
                                        .truncate()
                                        .w(gpui::relative(0.38))
                                        .flex_none()
                                        .tooltip(p.tip(id.clone())),
                                )
                                .child(self.candidate_select(id, options, p, cx)),
                        )
                        .child(
                            text(&summary, 12., p.sub)
                                .id(format!("offer-rate-{id}"))
                                .truncate()
                                .tooltip(
                                    p.tip(format!("{}\n{summary}", rate.attribution(self.lang()))),
                                ),
                        ),
                )
                .child(self.sync_row_action(id, true, p, cx))
                .child(
                    p.button(format!("price-accept-{id}"), "")
                        .child(icon(CIRCLE_CHECK, 14., p.accent))
                        .child(if expired {
                            self.t("已过期", "Expired")
                        } else {
                            self.t("确认候选", "Review")
                        })
                        .when(expired, |el| el.opacity(0.6).cursor_default())
                        .when(!expired, |el| {
                            el.on_click(cx.listener(move |ui, _, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.preedit.clear();
                                ui.prices
                                    .open(action.clone(), ui.prefs.pricing.0.get(&action).cloned());
                                cx.notify();
                            }))
                        }),
                ),
        )
    }

    pub(super) fn price_list(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let state = &self.prices;
        let (rows, total) = state.discover(&self.prefs, state.filter);
        let missing = total - self.prefs.pricing.0.len();
        let compact = width < 840.;
        let mut entries = Vec::new();
        if state.filter != Filter::Candidates {
            entries.extend(
                rows.iter()
                    .enumerate()
                    .filter(|(_, m)| m.rates.is_some())
                    .map(|(i, _)| Entry::Saved(i)),
            );
            let mut empty = rows
                .iter()
                .enumerate()
                .filter(|(_, m)| m.rates.is_none())
                .collect::<Vec<_>>();
            empty.sort_by_key(|(_, m)| state.unmatched.binary_search(&m.id).is_err());
            if !entries.is_empty() && !empty.is_empty() {
                entries.push(Entry::Heading(Filter::Missing, empty.len()));
            }
            entries.extend(empty.into_iter().map(|(i, _)| Entry::Missing(i)));
        }
        let visible = rows
            .iter()
            .enumerate()
            .filter(|(_, m)| state.candidates.contains_key(&m.id));
        let matched = visible.clone().count();
        if matches!(state.filter, Filter::All | Filter::Candidates) {
            if !entries.is_empty() && matched > 0 {
                entries.push(Entry::Heading(Filter::Candidates, matched));
            }
            entries.extend(visible.map(|(i, _)| Entry::Offer(i)));
        }
        let pad = if compact { 10. } else { 16. };
        let mut table = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .overflow_hidden()
            .p(px(pad))
            .child(self.price_controls(missing, matched, compact, p, cx));
        if matches!(entries.first(), Some(Entry::Saved(_))) {
            table = table.child(self.saved_header(compact, p));
        }
        if entries.is_empty() {
            let (title, hint) = match state.filter {
                Filter::Missing if missing == 0 => (
                    self.t("暂无缺价模型", "No missing prices"),
                    self.t(
                        "可识别本地模型，检查新的历史记录。",
                        "Discover local models to check for new usage.",
                    ),
                ),
                Filter::Candidates if state.candidates.is_empty() => (
                    self.t("没有待确认的候选", "No suggestions"),
                    self.t(
                        "同步价格或在更多菜单中使用本地匹配。",
                        "Sync prices or choose Local match from More.",
                    ),
                ),
                _ if total == 0 => (
                    self.t("还没有模型", "No models yet"),
                    self.t(
                        "添加供应商、识别本地模型或手动添加价格。",
                        "Add a provider, discover models or enter a price.",
                    ),
                ),
                _ => (
                    self.t("没有匹配的模型价格", "No matching model prices"),
                    self.t("试试其他筛选条件。", "Try a different filter."),
                ),
            };
            table = table.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(icon(COINS, 23., p.muted))
                    .child(text(title, 15., p.text))
                    .child(text(hint, 12., p.muted)),
            );
        } else {
            let list = uniform_list(
                "price-rows",
                entries.len(),
                cx.processor(move |ui, indices: Range<usize>, _, cx| {
                    indices
                        .map(|index| match entries[index] {
                            Entry::Saved(i) => ui.saved_row(&rows[i], compact, p, cx),
                            Entry::Missing(i) => ui.missing_row(&rows[i], compact, p, cx),
                            Entry::Offer(i) => ui.offer_row(&rows[i], compact, p, cx),
                            Entry::Heading(filter, n) => {
                                let (path, label) = if filter == Filter::Missing {
                                    (ALERT, ui.t("缺失价格", "Missing prices"))
                                } else {
                                    (SPARKLES, ui.t("同步候选确认", "Review suggested prices"))
                                };
                                row()
                                    .h(px(62.))
                                    .gap(px(9.))
                                    .child(icon(path, 16., p.accent))
                                    .child(text(label, 14., p.text).font_weight(FontWeight::MEDIUM))
                                    .child(p.badge(n.to_string()))
                            }
                        })
                        .collect()
                }),
            )
            .w_full()
            .track_scroll(&state.scroll)
            .flex_1()
            .min_h_0();
            let handle = state.scroll.0.borrow().base_handle.clone();
            let scroll = col()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .child(scroll_hint(&handle, p))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(8.))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|ui, e: &gpui::MouseDownEvent, _, cx| {
                                ui.seek_prices(e.position.y.into(), true, cx)
                            }),
                        ),
                );
            table = table.child(scroll);
        }
        let description = self.t(
            "管理本地模型定价、识别历史模型，并从 LiteLLM / OpenRouter 同步候选价格。",
            "Manage local prices, discover models and review quotes from LiteLLM / OpenRouter.",
        );
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .on_mouse_move(cx.listener(|ui, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) && ui.prices.scroll_grab.is_some() {
                    ui.seek_prices(e.position.y.into(), false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ui, _, _, _| ui.prices.scroll_grab = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|ui, _, _, _| ui.prices.scroll_grab = None),
            )
            .child(self.settings_heading(self.t("模型价格", "Model prices"), description, p, cx))
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .p(px(pad))
                    .gap(px(if compact { 10. } else { 20. }))
                    .child(self.price_overview(missing, compact, p, cx))
                    .child(table),
            )
    }

    fn seek_prices(&mut self, y: f32, start: bool, cx: &mut Context<Self>) {
        let handle = self.prices.scroll.0.borrow().base_handle.clone();
        let bounds = handle.bounds();
        let max = f32::from(handle.max_offset().y);
        let track = f32::from(bounds.size.height) - 8.;
        if max < 1. || track <= 12. {
            return;
        }
        let thumb = (track * track / (track + max)).max(12.);
        let cursor = y - f32::from(bounds.top()) - 4.;
        if start {
            let grab = cursor + (track - thumb) * f32::from(handle.offset().y) / max;
            self.prices.scroll_grab = Some(if (0.0..=thumb).contains(&grab) {
                grab
            } else {
                thumb * 0.5
            });
        }
        let ratio = ((cursor - self.prices.scroll_grab.unwrap_or_default()) / (track - thumb))
            .clamp(0., 1.);
        handle.set_offset(gpui::point(px(0.), px(-max * ratio)));
        cx.notify();
    }
}
