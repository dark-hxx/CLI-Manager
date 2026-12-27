//! Keyed rows: the selection travels with the item, not with the drop slot.
use super::{
    Section,
    appearance::{INFO_COUNT, INFO_ORDER, default_info},
    status_bar::{APP, BOLT, CPU, RAM, RATES, resource},
};
use crate::{
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    Div, DragMoveEvent, FontWeight, Render, Window, anchored, point, prelude::*, px, rgb, rgba,
};

const GRIP: &str = "GripVertical";

fn extra(id: usize) -> bool {
    matches!(id, 0..=5 | 9 | 10)
}

fn move_to(items: &mut [(usize, bool)], from: usize, to: usize) -> bool {
    if from == to || extra(from) != extra(to) {
        return false;
    }
    let slots = items
        .iter()
        .enumerate()
        .filter_map(|(i, (id, _))| (extra(*id) == extra(from)).then_some(i))
        .collect::<Vec<_>>();
    let Some(a) = slots.iter().position(|&i| items[i].0 == from) else {
        return false;
    };
    let Some(b) = slots.iter().position(|&i| items[i].0 == to) else {
        return false;
    };
    let item = items[slots[a]];
    if a < b {
        for i in a..b {
            items[slots[i]] = items[slots[i + 1]]
        }
    } else {
        for i in (b + 1..=a).rev() {
            items[slots[i]] = items[slots[i - 1]]
        }
    }
    items[slots[b]] = item;
    true
}
fn reset_order(items: &mut [(usize, bool)]) {
    items.sort_by_key(|(id, _)| INFO_ORDER.iter().position(|i| i == id));
}

#[derive(Clone)]
pub(super) struct InfoDrag {
    id: usize,
    index: usize,
    label: &'static str,
    theme: Theme,
}
impl Render for InfoDrag {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        anchored()
            .position(w.mouse_position())
            .offset(point(px(10.), px(12.)))
            .child(
                row()
                    .py(px(8.))
                    .px(px(12.))
                    .gap(px(8.))
                    .shadow_md()
                    .rounded_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .child(icon(GRIP, 14., p.sub))
                    .child(text(self.label, 13., p.text)),
            )
    }
}

impl Workspace {
    pub(super) fn info_drag_scroll(
        &mut self,
        e: &DragMoveEvent<InfoDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = e.event.position;
        if !e.bounds.contains(&pos) {
            return;
        }
        let dy = if pos.y < e.bounds.top() + px(30.) {
            16.
        } else if pos.y > e.bounds.bottom() - px(30.) {
            -16.
        } else {
            return;
        };
        let handle = &self.preferences.info_scroll;
        let old = handle.offset();
        handle.set_offset(point(old.x, old.y + px(dy)));
        cx.notify();
    }
    fn info_move(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.page == Page::Settings
            && self.section == Section::InfoBar
            && self.provider_writable(cx)
            && move_to(&mut self.prefs.appearance.info, from, to)
        {
            self.save();
            cx.notify();
        }
    }

    pub(super) fn info_meta(&self, id: usize) -> (&'static str, &'static str, &'static str) {
        match id {
            15 => (
                BOLT,
                "12.4M",
                self.t(
                    "所选本地历史中今天的 Token 总量（含缓存）。",
                    "Today's tokens across selected local histories, including cache.",
                ),
            ),
            16 => (
                "Database",
                "$3.420",
                self.t(
                    "按模型价格估算的今日花费（USD）。",
                    "Estimated cost today using local model prices (USD).",
                ),
            ),
            17 => (
                "brand/Claude/Color",
                "Claude 8.1M",
                self.t(
                    "今天 Claude Code 的 Token 总量。",
                    "Today's Claude Code tokens.",
                ),
            ),
            18 => (
                "brand/OpenAI/Mono",
                "Codex 4.3M",
                self.t("今天 Codex 的 Token 总量。", "Today's Codex tokens."),
            ),
            24 | 25 => (
                if id == 24 {
                    "brand/Claude/Color"
                } else {
                    "brand/OpenAI/Mono"
                },
                self.t("5h 28% · 周 36%", "5h 28% · wk 36%"),
                self.t(
                    "套餐 5 小时与每周已用额度，会联网查询。",
                    "Used 5-hour and weekly plan quota. Queried online.",
                ),
            ),
            26 => (
                "brand/Antigravity/Color",
                self.t("5h 28% · 周 36%", "5h 28% · wk 36%"),
                self.t(
                    "Gemini 5 小时与每周已用额度，由 agy 查询。",
                    "Used 5-hour and weekly Gemini quota, via agy.",
                ),
            ),
            19 => (
                "Activity",
                "2",
                self.t(
                    "通过任务 Hook 报告正在执行的 AI 会话。",
                    "AI sessions reporting a running task via hooks.",
                ),
            ),
            20 => (
                "BellRing",
                "1",
                self.t(
                    "等待权限确认的会话，点击信息栏跳转。需任务 Hook。",
                    "Permission requests via task hooks. Click in the bar to switch.",
                ),
            ),
            21 => (
                BRANCH,
                "Claude · 2",
                self.t(
                    "当前终端的 AI 工具和已关联的子代理数量。",
                    "Active AI tool and linked subagent count.",
                ),
            ),
            6 => (
                CPU,
                "23%",
                self.t("CPU 总占用率。", "Total processor utilization."),
            ),
            7 if !cfg!(windows) => (RAM, "61%", self.t("物理内存占用率。", "Physical RAM used.")),
            8 if !cfg!(windows) => (
                APP,
                "412 MB",
                self.t(
                    "仅统计主进程驻留内存，不含终端子进程。",
                    "Main process resident memory only, excluding terminals.",
                ),
            ),
            22 | 23 if !cfg!(windows) => (
                if id == 22 { "Gauge" } else { "Layers" },
                "—",
                self.t("当前系统暂不提供此指标。", "Unavailable on this system."),
            ),
            7 => (
                RAM,
                "61%",
                self.t(
                    "物理内存占用率，悬停查看系统提交用量。",
                    "Physical RAM used. Hover to see committed memory.",
                ),
            ),
            8 => (
                APP,
                "412 MB",
                self.t(
                    "CLI-Manager 自身占用的物理内存，点击可一键释放。",
                    "Physical memory used by CLI-Manager itself. Click to free memory.",
                ),
            ),
            22 => (
                "Gauge",
                "17%",
                self.t(
                    "GPU 引擎占用率（仅 Windows）。",
                    "GPU engine utilization (Windows).",
                ),
            ),
            23 => (
                "Layers",
                "2.1 GB",
                self.t(
                    "专用显存已用量（仅 Windows）。",
                    "Dedicated GPU memory in use (Windows).",
                ),
            ),
            11 => (
                RATES[0],
                "128 KB/s",
                self.t("网络上行速度。", "Network upload rate."),
            ),
            12 => (
                RATES[1],
                "2.4 MB/s",
                self.t("网络下行速度。", "Network download rate."),
            ),
            13 => (
                RATES[2],
                "R 12 MB/s",
                self.t(
                    "所有磁盘的读取速度合计。",
                    "Combined read rate across disks.",
                ),
            ),
            14 => (
                RATES[3],
                "W 3.2 MB/s",
                self.t(
                    "所有磁盘的写入速度合计。",
                    "Combined write rate across disks.",
                ),
            ),
            _ => (
                TERMINAL,
                "",
                self.t(
                    "CLI-Manager 工作台附加信息。",
                    "Additional CLI-Manager workspace information.",
                ),
            ),
        }
    }
    fn info_list(&self, extras: bool, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let items = a
            .info
            .iter()
            .copied()
            .filter(|(id, _)| extra(*id) == extras)
            .collect::<Vec<_>>();
        let labels = self.labels();
        let violet = if self.prefs.light { 0x6741bb } else { 0xc2a4fa };
        col()
            .flex_none()
            .rounded(px(9.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .when(!a.info_enabled, |e| e.opacity(0.6))
            .children(items.iter().enumerate().map(|(index, &(id, on))| {
                let label = labels[id];
                let (glyph, sample, hint) = self.info_meta(id);
                let drag = InfoDrag {
                    id,
                    index,
                    label,
                    theme: p,
                };
                let grip = row()
                    .id(("info-grip", id))
                    .size(px(22.))
                    .justify_center()
                    .rounded_md()
                    .cursor_grab()
                    .flex_none()
                    .tooltip(p.tip(self.t("拖动排序", "Drag to reorder")))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(icon(GRIP, 16., p.muted))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()));
                let arrow = |down: bool| {
                    let target = if down {
                        items.get(index + 1)
                    } else {
                        index.checked_sub(1).and_then(|i| items.get(i))
                    }
                    .map(|e| e.0);
                    let tip = if down {
                        self.t("下移", "Move down")
                    } else {
                        self.t("上移", "Move up")
                    };
                    row()
                        .id(("info-shift", id * 2 + usize::from(down)))
                        .size(px(24.))
                        .flex_none()
                        .rounded_md()
                        .justify_center()
                        .when(target.is_none(), |s| s.opacity(0.22))
                        .when_some(target, |el, to| {
                            el.cursor_pointer()
                                .tooltip(p.tip(tip))
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .on_click(cx.listener(move |ui, _, _, cx| ui.info_move(id, to, cx)))
                        })
                        .child(icon(if down { RATES[1] } else { RATES[0] }, 15., p.sub))
                };
                let (group, tint) = if resource(id) {
                    (self.t("系统", "System"), p.sub)
                } else if extras {
                    ("CLI-Manager", p.sub)
                } else {
                    ("AI", violet)
                };
                row()
                    .id(("info-row", id))
                    .flex_none()
                    .py(px(9.))
                    .px(px(12.))
                    .gap(px(10.))
                    .when(index != 0, |s| s.border_t_1().border_color(rgb(p.line)))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .drag_over::<InfoDrag>(move |s, d, _, _| {
                        if extra(d.id) != extras || d.id == id {
                            return s;
                        }
                        let s = s.bg(rgb(p.active)).border_color(rgb(p.accent));
                        if d.index < index {
                            s.border_b_2()
                        } else {
                            s.border_t_2()
                        }
                    })
                    .on_drop(cx.listener(move |ui, d: &InfoDrag, _, cx| ui.info_move(d.id, id, cx)))
                    .child(grip)
                    .child(if glyph.starts_with("brand/") {
                        crate::artwork::brand(glyph, 15., p.text)
                    } else {
                        p.home(glyph, 15., p.primary).into_any_element()
                    })
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(
                                        text(label, 13., p.text)
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .min_w_0(),
                                    )
                                    .child(
                                        text(group, 10., tint)
                                            .flex_none()
                                            .rounded_md()
                                            .px(px(5.))
                                            .bg(rgba((tint << 8) | 0x1c)),
                                    ),
                            )
                            .child(
                                text(hint, 12., p.muted)
                                    .truncate()
                                    .id(("info-description", id))
                                    .tooltip(p.tip(hint)),
                            ),
                    )
                    .when(width >= 625., |r| {
                        r.child(
                            text(sample, 12., p.muted)
                                .font_family(crate::platform::CODE_FONT)
                                .flex_none(),
                        )
                    })
                    .child(
                        row()
                            .flex_none()
                            .gap(px(2.))
                            .child(arrow(false))
                            .child(arrow(true)),
                    )
                    .child(self.preference_switch(
                        ("info-on", id),
                        on,
                        p,
                        move |ui, _| {
                            if let Some(item) =
                                ui.prefs.appearance.info.iter_mut().find(|e| e.0 == id)
                            {
                                item.1 = !item.1;
                            }
                        },
                        cx,
                    ))
            }))
    }
    pub(super) fn info_settings(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let visible = a.info_items().filter(|&id| !extra(id)).count();
        let extras = a.info_items().filter(|&id| extra(id)).count();
        let open = self.preferences.extra_info;
        let description = self.t(
            "开关决定是否显示，拖动或使用箭头调整顺序。AI 项靠左、系统项靠右，顺序在各自分组内生效；宽度不足时会被截断。",
            "Drag a handle or use the arrows to reorder. AI items stay left, system items right. Order applies within each group; narrow windows may truncate items.",
        );
        let hint = self.t(
            "关闭后停止信息栏采集。隐藏窗口时暂停刷新。",
            "Disable to stop bar sampling. Updates pause while hidden.",
        );
        col()
            .flex_none()
            .gap(px(22.))
            .child(
                col()
                    .flex_none()
                    .rounded_lg()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .overflow_hidden()
                    .child(
                        text(self.t("终端信息栏", "Terminal info bar"), 14., p.text)
                            .px(px(15.))
                            .py(px(14.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        row()
                            .bg(rgb(p.panel))
                            .gap(px(15.))
                            .px(px(15.))
                            .py(px(13.))
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        text(
                                            self.t("显示终端信息栏", "Show terminal info bar"),
                                            13.,
                                            p.text,
                                        )
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(text(hint, 12., p.muted)),
                            )
                            .child(self.preference_switch(
                                "info-enabled",
                                a.info_enabled,
                                p,
                                |ui, _| ui.prefs.appearance.info_enabled ^= true,
                                cx,
                            )),
                    ),
            )
            .child(
                col()
                    .flex_none()
                    .rounded_lg()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .p(px(15.))
                    .gap(px(10.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                text(self.t("显示项", "Items"), 14., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(
                                text(format!("{visible}/{}", INFO_COUNT - 8), 11., p.text)
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(rgba((p.primary << 8) | 0x20)),
                            ),
                    )
                    .child(text(description, 12., p.muted).line_height(px(19.)))
                    .child(self.info_list(false, width - 32., p, cx))
                    .child(
                        row().justify_end().child(
                            p.button("reset-info-order", self.t("恢复默认顺序", "Reset order"))
                                .bg(rgb(p.panel))
                                .border_0()
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if ui.provider_writable(cx) {
                                        reset_order(&mut ui.prefs.appearance.info);
                                        ui.save();
                                        cx.notify();
                                    }
                                })),
                        ),
                    ),
            )
            .child(
                row()
                    .id("extra-info")
                    .gap(px(8.))
                    .py(px(10.))
                    .cursor_pointer()
                    .child(icon(if open { DOWN } else { CHEVRON }, 14., p.sub))
                    .child(
                        text(
                            self.t("工作台附加信息", "Additional workspace items"),
                            13.,
                            p.sub,
                        )
                        .flex_1(),
                    )
                    .child(p.badge(format!("{extras} / 8")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.preferences.extra_info ^= true;
                        cx.notify()
                    })),
            )
            .when(open, |r| {
                r.child(self.info_list(true, width, p, cx)).child(
                    row().justify_end().child(
                        p.button("reset-info", self.t("还原默认", "Reset defaults"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if ui.provider_writable(cx) {
                                    ui.prefs.appearance.info = default_info();
                                    ui.save();
                                    cx.notify();
                                }
                            })),
                    ),
                )
            })
    }
}
#[test]
fn dragging_keeps_selection_and_reset_order_is_not_reset_visibility() {
    let mut data = default_info();
    data[1].1 = true;
    assert!(move_to(&mut data, 16, 7));
    assert!(data.iter().position(|i| i.0 == 16) > data.iter().position(|i| i.0 == 7));
    assert!(!move_to(&mut data, 16, 0));
    reset_order(&mut data);
    assert_eq!(data[1], (16, true));
}
