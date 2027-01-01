//! Flat, host-rendered cards. The sidecar can group validated fields and actions,
//! but cannot control styling, hit targets, confirmation, or keyboard handling.
mod flyout;
use super::{Control, Pick, Popup, Row, Workspace, panel::qr_view};
use crate::{
    plugins::services::{Dashboard, RowStatus, Section, Side},
    style::*,
};
use gpui::{
    AnyElement, Context, Div, Pixels, ScrollHandle, Size, canvas, deferred, div, prelude::*, px,
    relative, rgb, rgba,
};
use std::cell::Cell;

pub(super) struct Board {
    sections: Vec<Section>,
    aligned: bool,
    reveal: Cell<Option<usize>>,
    menu_scroll: ScrollHandle,
}

impl Row {
    pub(super) fn item(&self) -> Option<&str> {
        match &self.pick {
            Pick::Panel(a) => Some(&a.id),
            Pick::More(actions) => actions.first().map(|a| a.id.as_str()),
            Pick::Option { id, .. }
            | Pick::Field(
                Control::Choice { id, .. }
                | Control::Toggle { id, .. }
                | Control::Input { id, .. }
                | Control::Path { id, .. },
            ) => Some(id),
            _ => None,
        }
    }
}

impl Board {
    /// 控件所在记录行的名称和内容。行内编号只是序号，刷新后可能换成另一条记录。
    pub(super) fn record(&self, id: &str) -> Option<(&str, &str)> {
        self.sections
            .iter()
            .filter_map(|s| s.details.as_ref())
            .flat_map(|d| &d.rows)
            .find(|row| row.action.as_deref() == Some(id) || row.inline.iter().any(|i| i == id))
            .map(|row| (row.label.as_str(), row.value.as_str()))
    }

    /// 常驻表单里的字段。信息行和记录行里的输入框提交后立即生效，不算在内。
    pub(super) fn is_form(&self, id: &str) -> bool {
        self.record(id).is_none()
    }

    pub(super) fn reveal(&self, i: usize) {
        self.reveal.set(Some(i))
    }

    fn column(&self, rows: &[Row], side: Side) -> Option<usize> {
        rows.iter().position(|r| {
            r.item().is_some_and(|id| {
                self.sections
                    .iter()
                    .any(|s| s.side == side && s.items.iter().any(|item| item == id))
            })
        })
    }
}

/// Pull the original validated actions into one keyboard target. Opening it
/// expands the same actions; no synthetic id can reach the plugin.
fn take_menu(rows: &mut Vec<Row>, ids: &[String]) -> Option<Row> {
    let mut actions = Vec::with_capacity(ids.len());
    for id in ids {
        let index = rows.iter().position(|r| r.item() == Some(id))?;
        let Pick::Panel(action) = rows.remove(index).pick else {
            return None;
        };
        actions.push(action);
    }
    Some(Row {
        pick: Pick::More(actions),
        glyph: "",
        label: String::new(),
    })
}

impl Popup {
    pub(super) fn set_dashboard(&mut self, mut layout: Dashboard) -> Option<()> {
        layout.sections.sort_by_key(|s| s.side == Side::Right);
        // Arrange keyboard traversal to follow the same order as the cards.
        let mut ordered = Vec::with_capacity(self.rows.len());
        for section in &layout.sections {
            if let Some(d) = &section.details {
                if !d.menu.is_empty() {
                    ordered.push(take_menu(&mut self.rows, &d.menu)?);
                }
                for id in d.rows.iter().filter_map(|r| r.action.as_ref()) {
                    ordered.push(take_menu(&mut self.rows, std::slice::from_ref(id))?);
                }
            }
            for id in &section.items {
                if let Some(i) = self.rows.iter().position(|r| r.item() == Some(id.as_str())) {
                    ordered.push(self.rows.remove(i));
                }
            }
        }
        if self.rows.len() != 1 || !matches!(self.rows[0].pick, Pick::Close) {
            return None;
        }
        ordered.append(&mut self.rows);
        self.rows = ordered;
        self.cursor = self
            .rows
            .iter()
            .position(|r| !matches!(r.pick, Pick::More(_) | Pick::Close))
            .unwrap_or(0);
        self.dashboard = Some(Board {
            sections: layout.sections,
            aligned: layout.aligned,
            reveal: Default::default(),
            menu_scroll: Default::default(),
        });
        Some(())
    }

    pub(super) fn switch_column(&mut self, right: bool) {
        let side = if right { Side::Right } else { Side::Left };
        if let Some(index) = self
            .dashboard
            .as_ref()
            .and_then(|board| board.column(&self.rows, side))
        {
            self.select(index, false);
        }
    }
}

fn destructive(id: &str) -> bool {
    matches!(id, "component.stop" | "component.uninstall")
}

fn is_danger_drawer_action(id: &str) -> bool {
    destructive(id) || id == "logout"
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.)
    } else if bytes >= 1024 {
        format!("{:.0} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

fn format_speed(bps: u64) -> String {
    if bps >= 1 << 20 {
        format!("{:.1} MB/s", bps as f64 / 1_048_576.)
    } else if bps >= 1024 {
        format!("{:.0} KB/s", bps as f64 / 1024.)
    } else {
        format!("{bps} B/s")
    }
}

fn is_error_notice(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "失败",
        "错误",
        "不符",
        "超时",
        "无法",
        "无效",
        "拒绝",
        "failed",
        "error",
        "mismatch",
        "timed out",
        "invalid",
        "cannot",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn split_header_status(body: &str) -> (Option<&str>, Option<String>) {
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    match lines.as_slice() {
        [] => (None, None),
        [only] => {
            if only.chars().count() <= 24 && !is_error_notice(only) {
                (Some(*only), None)
            } else {
                (None, Some((*only).to_owned()))
            }
        }
        [rest @ .., last] => {
            if last.chars().count() <= 24 && !is_error_notice(last) {
                (Some(*last), Some(rest.join("\n")))
            } else {
                (None, Some(lines.join("\n")))
            }
        }
    }
}

// ScrollHandle::scroll_to_item works for direct children only. A keyboard
// target can be several levels down inside a wrapping strip of buttons.
fn reveal_target(scroll: ScrollHandle) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let clip = scroll.bounds();
            let dy = if bounds.top() < clip.top() {
                clip.top() - bounds.top() + px(8.)
            } else if bounds.bottom() > clip.bottom() {
                clip.bottom() - bounds.bottom() - px(8.)
            } else {
                return;
            };
            let mut offset = scroll.offset();
            offset.y += dy;
            scroll.set_offset(offset);
            window.on_next_frame(|window, _| window.refresh());
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

impl Workspace {
    fn component_progress_banner(
        &self,
        op: &crate::plugins::panel::ComponentOp,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let stage = op.progress.stage();
        let stats = op.progress.stats();
        let cancelled = op.progress.is_cancelled();
        let cancellable = op.progress.is_cancellable() && !cancelled;
        let elapsed = op.started.elapsed().as_secs();
        let stage_label = if cancelled {
            self.t("正在取消下载…", "Cancelling download…")
        } else {
            match stage {
                "check_update" => self.t("正在检查组件版本", "Checking for component updates"),
                "download" => self.t("正在下载组件", "Downloading component"),
                "install" => self.t("正在校验并安装组件", "Verifying and installing component"),
                "update" => self.t("正在校验并更新组件", "Verifying and updating component"),
                "uninstall" => self.t(
                    "正在卸载组件 · 保留数据",
                    "Removing component · Keeping data",
                ),
                "start" => self.t("正在启动并检查监听", "Starting and checking listener"),
                "stop" => self.t("正在停止服务", "Stopping service"),
                "restart" => self.t("正在重启服务并核对会话", "Restarting and checking sessions"),
                _ => self.t("正在核对配置与会话", "Checking settings and sessions"),
            }
        };
        let determinate = (stage == "download" && !cancelled)
            .then(|| stats.total.filter(|&t| t > 0))
            .flatten()
            .map(|total| (stats.downloaded as f32 / total as f32).clamp(0.02, 1.0));
        let bar = if let Some(ratio) = determinate {
            div()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .overflow_hidden()
                .bg(rgb(crate::settings::mix(p.panel, p.text, 12)))
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(rgb(p.accent))
                        .w(relative(ratio)),
                )
        } else {
            let phase = (op.started.elapsed().as_millis() % 1600) as f32 / 1600.;
            let offset = if phase < 0.5 {
                phase * 2. * 0.72
            } else {
                (1. - phase) * 2. * 0.72
            };
            row()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .overflow_hidden()
                .bg(rgb(crate::settings::mix(p.panel, p.text, 12)))
                .child(div().h_full().w(relative(offset)))
                .child(
                    div()
                        .h_full()
                        .w(relative(0.28))
                        .rounded_full()
                        .bg(rgb(if cancelled { p.muted } else { p.accent })),
                )
        };
        let detail = if cancelled {
            self.t(
                "正在中止下载并清理临时文件…",
                "Stopping download and cleaning up temporary files…",
            )
            .to_owned()
        } else if stage == "download" {
            let mut parts = Vec::new();
            if let Some(total) = stats.total.filter(|&t| t > 0) {
                let pct = (stats.downloaded.saturating_mul(100) / total).min(100);
                parts.push(format!(
                    "{} / {} ({pct}%)",
                    format_bytes(stats.downloaded),
                    format_bytes(total)
                ));
            } else if stats.downloaded > 0 {
                parts.push(format_bytes(stats.downloaded));
            } else {
                parts.push(
                    self.t("正在连接下载服务器…", "Connecting to download server…")
                        .to_owned(),
                );
            }
            if stats.speed_bps > 0 {
                parts.push(format_speed(stats.speed_bps));
            }
            parts.push(format!(
                "{} {} s",
                self.t("超时上限", "Timeout"),
                op.progress.timeout_secs
            ));
            parts.join(" · ")
        } else {
            self.t(
                "可点击「后台运行」继续使用其他功能，完成后会自动通知。",
                "Click Run in background to keep working; you will be notified when done.",
            )
            .to_owned()
        };
        col()
            .flex_none()
            .mx(px(14.))
            .mb(px(6.))
            .p(px(12.))
            .gap(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(crate::settings::mix(p.panel, p.accent, 28)))
            .bg(rgb(crate::settings::mix(p.panel, p.accent, 8)))
            .child(
                row()
                    .gap(px(8.))
                    .items_center()
                    .child(icon("Download", 15., p.accent))
                    .child(
                        text(format!("{stage_label} · {elapsed} s"), 13., p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        p.button("component-run-bg", self.t("后台运行", "Run in background"))
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .border_color(rgb(p.line))
                            .bg(rgb(p.panel))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.close_plugin_popup(cx);
                            })),
                    )
                    .when(cancellable, |d| {
                        d.child(
                            p.button("component-cancel", self.t("取消下载", "Cancel download"))
                                .h(px(26.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .border_color(rgb(crate::settings::mix(p.panel, p.red, 35)))
                                .bg(rgb(crate::settings::mix(p.panel, p.red, 8)))
                                .text_color(rgb(p.red))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    cx.stop_propagation();
                                    ui.cancel_component_op(cx);
                                })),
                        )
                    }),
            )
            .child(bar)
            .child(text(detail, 12., p.sub).whitespace_normal())
    }

    pub(super) fn plugin_dashboard(
        &self,
        model: &Popup,
        board: &Board,
        confirmation: Option<&Popup>,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let width = (size.width - px(30.)).max(px(120.)).min(px(860.));
        let dual = width >= px(760.)
            && [Side::Left, Side::Right]
                .iter()
                .all(|side| board.sections.iter().any(|s| s.side == *side));
        let close = model.rows.len() - 1;
        let active_op = self.plugins.active_component_for(&model.owner.0);
        let (status_pill, notice) = model
            .panel
            .as_ref()
            .map(|info| split_header_status(&info.body))
            .unwrap_or((None, None));
        let close_tip = if active_op.is_some() {
            self.t(
                "最小化到后台（继续运行） (Esc)",
                "Minimize to background (Esc)",
            )
        } else {
            self.t("关闭 (Esc)", "Close (Esc)")
        };
        let header = row()
            .flex_none()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .child(
                row()
                    .flex_none()
                    .size(px(36.))
                    .justify_center()
                    .rounded(px(10.))
                    .bg(rgb(p.active))
                    .child(p.home("Puzzle", 19., p.accent)),
            )
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        text(&model.title, 16., p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .when_some(status_pill, |r, pill_text| {
                        let connected = matches!(pill_text, "已连接" | "Connected");
                        let tone = if connected { p.green } else { p.sub };
                        r.child(
                            row()
                                .flex_none()
                                .px(px(8.))
                                .h(px(20.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(crate::settings::mix(p.panel, tone, 26)))
                                .bg(rgb(crate::settings::mix(p.panel, tone, 10)))
                                .child(
                                    text(pill_text, 11.5, tone)
                                        .font_weight(gpui::FontWeight::MEDIUM),
                                ),
                        )
                    }),
            )
            .child(
                p.icon_button("dashboard-close", CROSS)
                    .when(model.keyboard_nav && model.cursor == close, |d| {
                        d.bg(rgb(p.active))
                    })
                    .tooltip(p.tip(close_tip))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(close, cx)
                    })),
            );
        let banner = if let Some(op) = active_op {
            Some(self.component_progress_banner(op, p, cx))
        } else if let Some(msg) = &model.progress {
            Some(
                row()
                    .flex_none()
                    .mx(px(14.))
                    .mb(px(6.))
                    .px(px(12.))
                    .py(px(9.))
                    .gap(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(crate::settings::mix(p.panel, p.accent, 26)))
                    .bg(rgb(crate::settings::mix(p.panel, p.accent, 8)))
                    .child(icon("Info", 15., p.accent))
                    .child(
                        text(msg, 12.5, p.text)
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal(),
                    ),
            )
        } else if let Some(notice_text) = notice {
            let error = is_error_notice(&notice_text);
            let tone = if error { p.red } else { p.accent };
            Some(
                row()
                    .flex_none()
                    .items_start()
                    .mx(px(14.))
                    .mb(px(6.))
                    .px(px(12.))
                    .py(px(9.))
                    .gap(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(crate::settings::mix(p.panel, tone, 28)))
                    .bg(rgb(crate::settings::mix(p.panel, tone, 8)))
                    .child(icon(if error { "CircleAlert" } else { "Info" }, 15., tone).mt(px(2.)))
                    .child(
                        div()
                            .id("dashboard-notice-body")
                            .flex_1()
                            .min_w_0()
                            .max_h(px(110.))
                            .overflow_y_scroll()
                            .child(
                                text(notice_text, 12.5, if error { p.red } else { p.text })
                                    .line_height(px(18.))
                                    .whitespace_normal(),
                            ),
                    ),
            )
        } else {
            None
        };
        let reveal = board.reveal.take();
        let cards = |side: Side| {
            col()
                .min_w_0()
                .gap(px(12.))
                .when_else(dual, |c| c.flex_1(), |c| c.w_full().flex_none())
                .children(
                    board
                        .sections
                        .iter()
                        .filter(|s| s.side == side)
                        .enumerate()
                        .map(|(index, s)| self.dashboard_section(model, s, index, p, reveal, cx)),
                )
        };
        let content = if dual && board.aligned {
            // 同序的左右两张卡片放进同一行，高的一张决定行高，下面的卡片也随之对齐。
            let on = |side| board.sections.iter().filter(move |s| s.side == side);
            let rows = on(Side::Left).count().max(on(Side::Right).count());
            col().children((0..rows).map(|index| {
                row().flex_none().items_stretch().gap(px(14.)).children(
                    [Side::Left, Side::Right].map(|side| {
                        on(side)
                            .nth(index)
                            .map_or_else(div, |s| {
                                self.dashboard_section(model, s, index, p, reveal, cx)
                            })
                            .flex_1()
                            .min_w_0()
                    }),
                )
            }))
        } else {
            let content = if dual { row().items_start() } else { col() };
            content.children(
                [Side::Left, Side::Right]
                    .into_iter()
                    .filter(|side| board.sections.iter().any(|s| s.side == *side))
                    .map(cards),
            )
        };
        let body_busy = model.live.busy || active_op.is_some() || model.progress.is_some();
        let scroll = col()
            .id("plugin-dashboard-body")
            .min_h_0()
            .max_h((size.height - px(129.)).max(px(54.)).min(px(720.)))
            .track_scroll(&model.scroll)
            .when(body_busy, |d| d.opacity(0.78))
            .overflow_y_scroll()
            .child(
                content
                    .w_full()
                    .flex_none()
                    .px(px(18.))
                    .pb(px(18.))
                    .pt(px(4.))
                    .gap(px(14.)),
            );
        let floating_open = model.menu_items().is_some();
        let dialog = p
            .floating_menu("plugin-dashboard")
            .w(width)
            .max_h(size.height - px(20.))
            .p_0()
            .rounded(px(14.))
            .child(header)
            .when_some(banner, |d, b| d.child(b))
            .child(scroll)
            .child(scroll_hint(&model.scroll, p))
            .when(confirmation.is_none() && !floating_open, |dialog| {
                dialog.on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(p) = &mut ui.plugins.popup {
                        if p.live.editor.is_some() {
                            p.live.editor = None;
                            ui.preedit.clear();
                            cx.notify();
                            return;
                        }
                        if p.dismiss_dropdown() {
                            cx.notify();
                            return;
                        }
                    }
                    ui.close_plugin_popup(cx);
                }))
            });
        deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000060))
                .child(dialog)
                .when(floating_open, |d| {
                    d.child(div().absolute().inset_0().occlude().on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|ui, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(popup) = &mut ui.plugins.popup {
                                popup.dismiss_dropdown();
                            }
                            cx.notify();
                        }),
                    ))
                })
                .when_some(confirmation, |d, prompt| {
                    d.child(self.inline_confirmation(prompt, p, size, cx))
                }),
        )
        .with_priority(4)
        .into_any_element()
    }

    // Consent is a short modal over the same surface, never a replacement menu.
    fn inline_confirmation(
        &self,
        prompt: &Popup,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(picker) = self.project_picker(prompt, p, size, cx) {
            return picker;
        }
        let danger = prompt
            .rows
            .iter()
            .any(|row| matches!(&row.pick, Pick::Submit { id, .. } if destructive(id)));
        let source = self
            .plugins
            .items
            .iter()
            .find(|item| prompt.matches(item))
            .map(|item| item.manifest.display_name(self.lang()))
            .unwrap_or_else(|| self.t("插件", "Plugin"));
        let buttons = row().flex_none().justify_end().gap(px(10.)).children(
            prompt.rows.iter().enumerate().map(|(index, action)| {
                let cancel = matches!(action.pick, Pick::Cancel);
                let label = if cancel {
                    self.t("取消", "Cancel")
                } else {
                    &action.label
                };
                let id = ("inline-confirm", index);
                let button = if cancel {
                    p.button(id, "")
                } else {
                    p.primary(id)
                };
                button
                    .px(px(15.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .when(!cancel && danger, |d| {
                        d.bg(rgb(0xba3636)).hover(|d| d.bg(rgb(0xa22e2e)))
                    })
                    .when(prompt.keyboard_nav && prompt.cursor == index, |d| {
                        d.border_color(rgb(p.accent))
                    })
                    .child(text(
                        label,
                        13.,
                        if cancel {
                            p.text
                        } else if danger {
                            0xffffff
                        } else {
                            p.on_primary
                        },
                    ))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(index, cx);
                    }))
            }),
        );
        let modal = p
            .floating_menu("inline-consent")
            .w((size.width - px(48.)).min(px(510.)))
            .rounded(px(14.))
            .p(px(18.))
            .gap(px(14.))
            .child(
                row()
                    .gap(px(8.))
                    .when(danger, |d| d.child(icon("CircleAlert", 17., p.red)))
                    .child(
                        text(&prompt.title, 16., p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .whitespace_normal(),
                    ),
            )
            .when(!prompt.subtitle.is_empty(), |d| {
                d.child(
                    div()
                        .id("inline-consent-detail")
                        .track_scroll(&prompt.scroll)
                        .max_h((size.height - px(195.)).min(px(340.)).max(px(60.)))
                        .overflow_y_scroll()
                        .child(
                            text(&prompt.subtitle, 13., p.text)
                                .line_height(px(21.))
                                .whitespace_normal(),
                        ),
                )
            })
            .child(scroll_hint(&prompt.scroll, p))
            .child(
                text(
                    format!(
                        "{}{source} · v{}",
                        self.t("来源：", "Source: "),
                        prompt.owner.1
                    ),
                    12.,
                    p.sub,
                )
                .truncate()
                .id("plugin-consent-origin")
                .tooltip(p.tip(prompt.owner.0.clone())),
            )
            .child(buttons)
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                cx.stop_propagation();
                ui.click_plugin_row(0, cx);
            }));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000080))
            .child(modal)
    }

    fn inline_trigger(
        &self,
        model: &Popup,
        target_id: &str,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Option<(bool, AnyElement)> {
        let index = model
            .rows
            .iter()
            .position(|r| r.item() == Some(target_id))?;
        let row_item = &model.rows[index];
        let is_open_choice = matches!(row_item.pick, Pick::Field(Control::Choice { .. }))
            && model
                .rows
                .get(index + 1)
                .is_some_and(|r| matches!(r.pick, Pick::Option { .. }));
        match &row_item.pick {
            Pick::Panel(action) => {
                let icon_asset = action
                    .icon
                    .as_deref()
                    .and_then(crate::plugins::services::panel_icon_asset);
                let el = if let Some(asset) = icon_asset {
                    row()
                        .id(("inline-icon", index))
                        .flex_none()
                        .size(px(26.))
                        .justify_center()
                        .items_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .tooltip(p.tip(action.label.clone()))
                        .child(icon(asset, 14.5, p.sub))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.click_plugin_row(index, cx);
                        }))
                        .into_any_element()
                } else {
                    let fg = if action.danger { p.red } else { p.blue };
                    row()
                        .id(("inline-link", index))
                        .flex_none()
                        .h(px(24.))
                        .px(px(6.))
                        .items_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .child(text(&action.label, 12.5, fg))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.click_plugin_row(index, cx);
                        }))
                        .into_any_element()
                };
                Some((icon_asset.is_none(), el))
            }
            Pick::Field(Control::Choice {
                label,
                selected,
                options,
                ..
            }) => {
                let display = if label.is_empty() {
                    options
                        .iter()
                        .find(|o| o.value == *selected)
                        .map(|o| o.label.clone())
                        .unwrap_or_default()
                } else {
                    label.clone()
                };
                let fg = if label.is_empty() { p.text } else { p.blue };
                let el = row()
                    .id(("inline-choice", index))
                    .relative()
                    .flex_none()
                    .h(px(24.))
                    .px(px(if label.is_empty() { 4. } else { 6. }))
                    .gap(px(3.))
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(is_open_choice, |d| d.bg(rgb(p.hover)))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(text(display, 12.5, fg).font_weight(if label.is_empty() {
                        gpui::FontWeight::MEDIUM
                    } else {
                        gpui::FontWeight::NORMAL
                    }))
                    .when(label.is_empty(), |d| d.child(icon(DOWN, 13., p.sub)))
                    .when(is_open_choice, |d| {
                        d.child(self.menu_actions(model, index, true, p, reveal, cx))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(index, cx);
                    }))
                    .into_any_element();
                Some((true, el))
            }
            Pick::Field(Control::Input {
                label, icon: ico, ..
            }) => {
                let icon_asset = ico
                    .as_deref()
                    .and_then(crate::plugins::services::panel_icon_asset);
                let el = if let Some(asset) = icon_asset {
                    row()
                        .id(("inline-input-icon", index))
                        .flex_none()
                        .size(px(26.))
                        .justify_center()
                        .items_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .tooltip(p.tip(label.clone()))
                        .child(icon(asset, 14.5, p.sub))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.click_plugin_row(index, cx);
                        }))
                        .into_any_element()
                } else {
                    row()
                        .id(("inline-input-link", index))
                        .flex_none()
                        .h(px(24.))
                        .px(px(6.))
                        .items_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .child(text(label, 12.5, p.blue))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.click_plugin_row(index, cx);
                        }))
                        .into_any_element()
                };
                Some((icon_asset.is_none(), el))
            }
            Pick::Field(Control::Toggle { label, on, .. }) => {
                let el = row()
                    .id(("inline-toggle", index))
                    .flex_none()
                    .gap(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .child(text(label, 12., p.sub))
                    .child(self.switch_view(("inline-switch", index), *on, p))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(index, cx);
                    }))
                    .into_any_element();
                Some((false, el))
            }
            _ => None,
        }
    }

    fn dashboard_summary(
        &self,
        model: &Popup,
        section: &Section,
        section_index: usize,
        header_menu: Option<usize>,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        let remaining = section.qr.then(|| model.live.remaining()).flatten();
        let details = section.details.as_ref();
        let menu_at = |id: &String| {
            model
                .rows
                .iter()
                .position(|r| matches!(r.pick, Pick::More(_)) && r.item() == Some(id.as_str()))
        };
        let mut card = col()
            .flex_none()
            .min_w_0()
            .border_1()
            .border_color(p.menu_border())
            .rounded(px(14.))
            .p(px(18.))
            .gap(px(12.))
            .bg(rgb(p.panel))
            .child(
                col()
                    .flex_none()
                    .gap(px(3.))
                    .child(
                        row()
                            .gap(px(8.))
                            .flex_none()
                            .items_center()
                            .child(
                                text(&section.title, 16.5, p.text)
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .when_some(header_menu, |d, i| {
                                d.child(self.card_menu_trigger(model, i, false, p, reveal, cx))
                            })
                            .when_some(remaining, |d, s| {
                                d.child(if s == 0 {
                                    text(self.t("已过期", "Expired"), 12., p.red)
                                } else {
                                    text(format!("{:02}:{:02}", s / 60, s % 60), 12., p.accent)
                                })
                            }),
                    )
                    .when(!section.body.is_empty(), |c| {
                        c.child(
                            text(&section.body, 12.5, p.sub)
                                .line_height(px(18.))
                                .whitespace_normal(),
                        )
                    }),
            );
        if let Some(details) = details {
            if details.project
                && let Some(project) = self.project()
            {
                card = card.child(
                    row()
                        .gap(px(10.))
                        .justify_between()
                        .child(text(self.t("当前项目", "Current project"), 12.5, p.sub).flex_none())
                        .child(text(&project.name, 13., p.text).min_w_0().truncate()),
                );
            }
            for (n, info) in details.rows.iter().enumerate() {
                let anchor = info.action.as_ref().and_then(menu_at);
                let value = info.value.clone();
                let copy_payload = info.copy_value.clone().unwrap_or_else(|| value.clone());
                let key = format!(
                    "panel-info-{}-{section_index}-{n}",
                    section.side == Side::Left
                );
                let line = if info.copy {
                    let mut left_items: Vec<AnyElement> = Vec::new();
                    let mut right_items: Vec<AnyElement> = Vec::new();
                    let mut open_choice = false;
                    let mut editing_input: Option<(usize, &crate::find::Line, String)> = None;
                    for id in &info.inline {
                        if let Some(idx) = model.rows.iter().position(|r| r.item() == Some(id)) {
                            if let Pick::Field(Control::Choice { .. }) = &model.rows[idx].pick
                                && model
                                    .rows
                                    .get(idx + 1)
                                    .is_some_and(|r| matches!(r.pick, Pick::Option { .. }))
                            {
                                open_choice = true;
                            }
                            if let Pick::Field(Control::Input { placeholder, .. }) =
                                &model.rows[idx].pick
                                && let Some((_, line)) =
                                    model.live.editor.as_ref().filter(|(ei, _)| *ei == idx)
                            {
                                editing_input = Some((idx, line, placeholder.clone()));
                            }
                        }
                        if let Some((is_left, el)) = self.inline_trigger(model, id, p, reveal, cx) {
                            if is_left {
                                left_items.push(el);
                            } else {
                                right_items.push(el);
                            }
                        }
                    }
                    let header = row()
                        .flex_none()
                        .min_w_0()
                        .min_h(px(24.))
                        .items_center()
                        .gap(px(4.))
                        .when(!info.label.is_empty(), |r| {
                            r.child(
                                text(&info.label, 12.5, p.sub)
                                    .mr(px(4.))
                                    .flex_none()
                                    .id(format!("{key}-label"))
                                    .tooltip(p.tip(info.label.clone())),
                            )
                        })
                        .children(left_items)
                        .child(row().flex_1())
                        .children(right_items);
                    let box_row = if let Some((ei, eline, placeholder)) = editing_input {
                        row()
                            .flex_none()
                            .w_full()
                            .h(px(44.))
                            .px(px(10.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(10.))
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.blue))
                            .child(self.text_input(self.line_input(eline, &placeholder), p, cx))
                            .child(
                                p.primary(("inline-submit", ei))
                                    .h(px(28.))
                                    .px(px(11.))
                                    .rounded(px(7.))
                                    .child(self.t("确定", "OK"))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        ui.click_plugin_row(ei, cx);
                                    })),
                            )
                            .into_any_element()
                    } else {
                        row()
                            .flex_none()
                            .min_w_0()
                            .h(px(44.))
                            .items_center()
                            .rounded(px(10.))
                            .bg(rgb(p.raised))
                            .border_1()
                            .border_color(rgb(if open_choice { p.blue } else { p.line }))
                            .child(
                                div().flex_1().min_w_0().px(px(14.)).child(
                                    text(&value, 16.5, p.text)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .truncate()
                                        .id(format!("{key}-value"))
                                        .tooltip(p.tip(copy_payload.clone())),
                                ),
                            )
                            .when_some(anchor, |d, i| {
                                d.child(self.more_button(model, i, p, reveal, cx))
                            })
                            .child(div().flex_none().w(px(1.)).h(px(18.)).bg(rgb(p.line)))
                            .child(
                                row()
                                    .id(key)
                                    .flex_none()
                                    .h_full()
                                    .px(px(14.))
                                    .gap(px(5.))
                                    .items_center()
                                    .rounded_r(px(9.))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(icon("Copy", 14., p.sub))
                                    .child(text(self.t("复制", "Copy"), 12.5, p.text))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        if !ui.plugins.busy
                                            && ui.plugins.popup.as_ref().is_some_and(|p| {
                                                p.dashboard.is_some()
                                                    && !p.live.busy
                                                    && !p.live.picking
                                            })
                                        {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                copy_payload.clone(),
                                            ));
                                            ui.show(ui.t("已复制", "Copied"), cx);
                                        }
                                    })),
                            )
                            .into_any_element()
                    };
                    col()
                        .flex_none()
                        .min_w_0()
                        .gap(px(6.))
                        .child(header)
                        .child(box_row)
                } else {
                    let more = anchor.map(|i| self.more_button(model, i, p, reveal, cx));
                    if let Some(status) = info.status {
                        // 输入框的入口（铅笔）紧跟名字，其余操作靠右；编辑时整行换成输入框。
                        let mut beside_name = Vec::new();
                        let mut trailing = Vec::new();
                        let mut editing = None;
                        for id in &info.inline {
                            let index = model.rows.iter().position(|r| r.item() == Some(id));
                            let input = index.and_then(|i| match &model.rows[i].pick {
                                Pick::Field(Control::Input { placeholder, .. }) => {
                                    Some((i, placeholder))
                                }
                                _ => None,
                            });
                            if let Some((i, placeholder)) = input
                                && let Some((_, line)) =
                                    model.live.editor.as_ref().filter(|(at, _)| *at == i)
                            {
                                editing = Some((i, line, placeholder));
                            }
                            if let Some((_, el)) = self.inline_trigger(model, id, p, reveal, cx) {
                                if input.is_some() {
                                    beside_name.push(el);
                                } else {
                                    trailing.push(el);
                                }
                            }
                        }
                        let dot = match status {
                            RowStatus::Online => p.green,
                            RowStatus::Busy => 0xe7c54e,
                            RowStatus::Error => p.red,
                            RowStatus::Offline => p.muted,
                        };
                        let head = row()
                            .min_w_0()
                            .min_h(px(28.))
                            .gap(px(8.))
                            .child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(dot)));
                        let head = if let Some((index, line, placeholder)) = editing {
                            head.child(self.line_field(line, placeholder, p, cx)).child(
                                p.primary(("record-submit", index))
                                    .flex_none()
                                    .h(px(28.))
                                    .px(px(11.))
                                    .rounded(px(7.))
                                    .child(self.t("确定", "OK"))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        ui.click_plugin_row(index, cx);
                                    })),
                            )
                        } else {
                            head.child(
                                text(&info.label, 13.5, p.text)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .min_w_0()
                                    .truncate()
                                    .id(format!("{key}-label"))
                                    .tooltip(p.tip(info.label.clone())),
                            )
                            .children(beside_name)
                            .child(div().flex_1())
                            .children(trailing)
                            .children(more)
                        };
                        card = card.child(
                            col()
                                .flex_none()
                                .min_w_0()
                                .when(n > 0, |c| {
                                    c.pt(px(12.)).border_t_1().border_color(p.menu_separator())
                                })
                                .child(head)
                                .child(
                                    text(&value, 12., p.sub)
                                        .min_w_0()
                                        .pl(px(16.))
                                        .line_height(px(17.))
                                        .truncate()
                                        .id(format!("{key}-value"))
                                        .tooltip(p.tip(value.clone())),
                                ),
                        );
                        continue;
                    }
                    let inline_els: Vec<AnyElement> = info
                        .inline
                        .iter()
                        .filter_map(|id| self.inline_trigger(model, id, p, reveal, cx))
                        .map(|(_, el)| el)
                        .collect();
                    let r = row()
                        .flex_none()
                        .min_w_0()
                        .gap(px(8.))
                        .min_h(px(28.))
                        .items_center()
                        .child(
                            text(&info.label, 12.5, p.text)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .min_w_0()
                                .max_w(relative(0.42))
                                .truncate()
                                .id(format!("{key}-label"))
                                .tooltip(p.tip(info.label.clone())),
                        )
                        .child(
                            text(&value, 12., p.sub)
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .id(format!("{key}-value"))
                                .tooltip(p.tip(value.clone())),
                        )
                        .children(inline_els)
                        .children(more);
                    col().flex_none().min_w_0().child(r)
                };
                card = card.child(line);
            }
        }
        card
    }

    fn dashboard_section(
        &self,
        model: &Popup,
        section: &Section,
        section_index: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        let details = section.details.as_ref();
        let mut consumed = std::collections::HashSet::new();
        if let Some(details) = details {
            for r in &details.rows {
                for id in &r.inline {
                    consumed.insert(id.as_str());
                }
            }
        }
        for r in &model.rows {
            if let Pick::Field(Control::Input {
                id,
                beside: Some(tid),
                ..
            }) = &r.pick
                && section.items.iter().any(|item| item == id)
            {
                consumed.insert(tid.as_str());
            }
        }
        let visible: Vec<_> = model
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                !matches!(r.pick, Pick::More(_) | Pick::Option { .. })
                    && r.item().is_some_and(|id| {
                        section.items.iter().any(|item| item == id) && !consumed.contains(id)
                    })
            })
            .collect();
        let action_count = visible
            .iter()
            .filter(|(_, r)| matches!(r.pick, Pick::Panel(_)))
            .count();
        let field_items: Vec<_> = visible
            .iter()
            .copied()
            .filter(|(_, r)| matches!(r.pick, Pick::Field(_)))
            .collect();
        let button_items: Vec<_> = visible
            .iter()
            .copied()
            .filter(|(_, r)| !matches!(r.pick, Pick::Field(_)))
            .collect();
        // 有并排的按钮时「更多」跟在按钮后面，否则放标题右侧。
        let in_footer = !button_items.is_empty()
            && (action_count != 1
                || details
                    .and_then(|d| d.primary.as_deref())
                    .is_none_or(|id| button_items.iter().all(|(_, r)| r.item() != Some(id))));
        let card_menu = details.and_then(|d| d.menu.first()).and_then(|id| {
            model
                .rows
                .iter()
                .position(|r| matches!(r.pick, Pick::More(_)) && r.item() == Some(id.as_str()))
        });
        let header_menu = card_menu.filter(|_| !in_footer);
        let footer_menu = card_menu.filter(|_| in_footer);
        let mut card =
            self.dashboard_summary(model, section, section_index, header_menu, p, reveal, cx);
        let remaining = section.qr.then(|| model.live.remaining()).flatten();
        if section.qr {
            let code = model
                .panel
                .as_ref()
                .and_then(|content| content.code.clone())
                .filter(|_| remaining != Some(0));
            if let Some(code) = code {
                card = card.child(
                    row()
                        .flex_none()
                        .justify_center()
                        .pt(px(4.))
                        .child(qr_view(code, 166.)),
                );
            }
        }
        if !field_items.is_empty() {
            card = card.child(col().flex_none().w_full().gap(px(12.)).children(
                field_items.into_iter().map(|(index, r)| {
                    let Pick::Field(control) = &r.pick else {
                        unreachable!()
                    };
                    div()
                        .relative()
                        .flex_none()
                        .w_full()
                        .when(reveal == Some(index), |d| {
                            d.child(reveal_target(model.scroll.clone()))
                        })
                        .child(self.live_field(model, index, control, p, cx))
                        .when(
                            model
                                .rows
                                .get(index + 1)
                                .is_some_and(|r| matches!(r.pick, Pick::Option { .. })),
                            |d| d.child(self.menu_actions(model, index, false, p, reveal, cx)),
                        )
                }),
            ));
        }
        if !button_items.is_empty() {
            card = card.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .gap(px(8.))
                    .children(button_items.into_iter().map(|(index, r)| {
                        let selected = model.keyboard_nav && model.cursor == index;
                        let primary =
                            details
                                .and_then(|d| d.primary.as_deref())
                                .is_some_and(|id| {
                                    Some(id) == r.item() && matches!(r.pick, Pick::Panel(_))
                                });
                        let wide_primary = primary && action_count == 1;
                        let entry = div()
                            .relative()
                            .flex_none()
                            .max_w(relative(1.))
                            .when(wide_primary, |d| d.w_full())
                            .when(reveal == Some(index), |d| {
                                d.child(reveal_target(model.scroll.clone()))
                            });
                        let id = ("dashboard-item", index);
                        let button = if primary {
                            p.primary(id)
                        } else {
                            p.button(id, "")
                        };
                        let button = button
                            .max_w(relative(1.))
                            .h(px(if wide_primary { 42. } else { 32. }))
                            .px(px(12.))
                            .rounded(px(if wide_primary { 10. } else { 7. }))
                            .when(wide_primary, |d| d.w_full().justify_center())
                            .when(selected, |d| {
                                d.border_1().border_color(rgb(if primary {
                                    p.on_primary
                                } else {
                                    p.accent
                                }))
                            })
                            .when(
                                !r.glyph.is_empty() && !matches!(r.pick, Pick::Panel(_)),
                                |d| d.child(icon(r.glyph, 13., p.accent)),
                            )
                            .child(
                                text(
                                    &r.label,
                                    if wide_primary { 14. } else { 12.5 },
                                    if primary {
                                        p.on_primary
                                    } else if selected {
                                        p.accent
                                    } else {
                                        p.text
                                    },
                                )
                                .when(wide_primary, |t| t.font_weight(gpui::FontWeight::SEMIBOLD))
                                .truncate()
                                .min_w_0(),
                            )
                            .when(
                                self.plugins
                                    .popup
                                    .as_ref()
                                    .is_some_and(|popup| popup.previous.is_none()),
                                |d| d.tooltip(p.tip(r.label.clone())),
                            )
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.click_plugin_row(index, cx);
                            }));
                        entry.child(button)
                    }))
                    .when_some(footer_menu, |r, i| {
                        r.child(self.card_menu_trigger(model, i, true, p, reveal, cx))
                    }),
            );
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_header_status_separates_pill_from_full_notice() {
        assert_eq!(split_header_status(""), (None, None));
        assert_eq!(split_header_status("未连接"), (Some("未连接"), None));
        assert_eq!(split_header_status("Connected"), (Some("Connected"), None));
        assert_eq!(
            split_header_status("下载超时，请重试\n未连接"),
            (Some("未连接"), Some("下载超时，请重试".into()))
        );
        assert_eq!(
            split_header_status("下载失败，请检查网络或代理"),
            (None, Some("下载失败，请检查网络或代理".into()))
        );
        assert!(is_error_notice("下载失败，请检查网络"));
        assert!(is_error_notice("Download timed out (600s limit)"));
        assert!(!is_error_notice("已是最新版本"));
    }

    #[test]
    fn byte_and_speed_formatters_scale_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(12 * 1024), "12 KiB");
        assert_eq!(format_bytes(15 * (1 << 20)), "15.0 MiB");
        assert_eq!(format_speed(800), "800 B/s");
        assert_eq!(format_speed(64 * 1024), "64 KB/s");
        assert_eq!(format_speed(2_621_440), "2.5 MB/s");
    }

    #[test]
    fn card_and_row_menus_open_and_dismiss_cleanly() {
        let item = crate::plugins::Item {
            origin: Default::default(),
            manifest: serde_json::from_value(serde_json::json!({
                "id":"demo.panel","name":"Demo","type":"native","version":"1.0.0",
                "target":"windows-x64","apiVersion":1,"entry":"bin/plugin.exe",
                "files":{},"permissions":[]
            }))
            .unwrap(),
            enabled: true,
            status: crate::plugins::Status::Running(1),
            values: Default::default(),
            previous: None,
            usage: None,
        };
        let spec = serde_json::from_value(serde_json::json!({
            "title":"Demo","body":"",
            "actions":[
                {"id":"refresh","label":"Refresh"},
                {"id":"stop","label":"Stop","confirm":true},
                {"id":"revoke","label":"Revoke","confirm":true}
            ],
            "live":{
                "controls":[],
                "dashboard":{"sections":[
                    {"side":"left","title":"Service","items":["refresh","stop"],
                     "details":{"menu":["refresh","stop"],"rows":[],"project":false}},
                    {"side":"right","title":"Devices","items":["revoke"],
                     "details":{"rows":[{"label":"Phone","value":"Now","action":"revoke","copy":false}],"menu":[],"project":false}}
                ]}
            }
        }))
        .unwrap();
        let mut popup = Popup::panel(&item, Some(1), spec, "Close").unwrap();
        assert!(popup.menu_items().is_none());
        popup.toggle_more(0);
        assert_eq!(popup.menu_items(), Some(1..3));
        popup.dismiss_dropdown();
        assert!(popup.menu_items().is_none());
        popup.toggle_more(1);
        assert_eq!(popup.menu_items(), Some(2..3));
    }
}
