use super::*;
use crate::style::*;
use crate::subagents::bridge::TaskPhase;
use gpui::{Div, FontWeight, Point, Size, anchored, deferred, prelude::*, px, rgb};

impl Workspace {
    pub(crate) fn background_tasks(&self) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .filter(|t| t.parked || (t.live() && self.task_state(t.id).is_some()))
    }

    pub(crate) fn open_tasks(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.popup(0, at, cx);
        if let Some(menu) = &mut self.menu {
            menu.tasks = true;
        }
    }

    // 仅从布局取下，保留 Tab、ConPTY、滚动历史、Hook 与退出通知。
    pub(crate) fn park_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && t.live()) else {
            return;
        };
        tab.parked = true;
        self.reset_input();
        for (&owner, layout) in &mut self.layouts {
            if !layout.visible(id) {
                continue;
            }
            let fallback = self
                .tabs
                .iter()
                .rev()
                .find(|t| t.project == owner && !t.parked)
                .map(|t| t.id);
            layout.remove(id, fallback);
            if layout.focus.is_some_and(|other| {
                self.tabs
                    .iter()
                    .any(|t| t.id == other && t.project != owner)
            }) {
                layout.focus = fallback;
                layout.collapse();
            }
        }
        cx.notify();
    }

    pub(crate) fn background_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        let ids: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| !t.parked && t.live())
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.park_tab(id, cx);
        }
        self.page = Page::Desk;
        self.open_tasks(gpui::point(px(0.), px(210.)), cx);
        window.minimize_window();
        cx.notify();
    }

    fn task_row(&self, tab: &Tab, p: Theme, cx: &Context<Self>) -> Div {
        let id = tab.id;
        let (label, ink) = match &tab.process {
            Process::Failed(_) => (self.t("失败", "Failed"), p.red),
            Process::Open(s) if s.done() && s.code().is_some_and(|code| code != 0) => {
                (self.t("失败", "Failed"), p.red)
            }
            Process::Open(s) if s.done() => (self.t("已完成", "Completed"), p.green),
            Process::Starting => (self.t("启动中", "Starting"), p.muted),
            _ => {
                if matches!(self.task_state(id), Some(TaskPhase::Waiting)) {
                    (self.t("待处理", "Attention"), p.accent)
                } else {
                    (self.t("执行中", "Running"), p.blue)
                }
            }
        };
        let location = tab
            .ssh
            .as_ref()
            .map(|h| format!("SSH · {}", h.name))
            .or_else(|| {
                self.prefs
                    .project(tab.project)
                    .map(|v| v.path.display().to_string())
            })
            .unwrap_or_default();
        let label_tool = self.prefs.tool_label(tab.tool);
        col()
            .flex_none()
            .p(px(11.))
            .gap(px(6.))
            .border_1()
            .rounded_lg()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .child(
                row()
                    .gap(px(7.))
                    .child(gpui::div().size(px(7.)).rounded_full().bg(rgb(ink)))
                    .child(
                        text(self.tab_title(tab), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(text(label, 12., ink)),
            )
            .child(text(location, 12., p.sub).truncate())
            .child(
                row()
                    .gap(px(7.))
                    .child(text(label_tool, 12., p.muted).flex_1().truncate())
                    .child(
                        p.button(
                            ("restore-task", id),
                            if tab.parked {
                                self.t("恢复", "Restore")
                            } else {
                                self.t("定位", "Focus")
                            },
                        )
                        .h(px(26.))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.menu = None;
                            ui.select_tab(id, cx);
                            cx.notify();
                        })),
                    )
                    .when(tab.parked, |e| {
                        e.child(
                            p.icon_button(("discard-task", id), TRASH)
                                .tooltip(p.tip(if tab.live() {
                                    self.t("丢弃", "Discard")
                                } else {
                                    self.t("删除", "Delete")
                                }))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.ask(Confirm::DiscardTask(id), cx)
                                })),
                        )
                    }),
            )
    }

    pub(crate) fn tasks_popover(
        &self,
        at: Point<Pixels>,
        p: Theme,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let count = self.background_tasks().count();
        let x = if self.prefs.workspace_layout.panel_left {
            44.
        } else {
            f32::from(viewport.width) - 410.
        };
        let list = col()
            .id("tasks-popup")
            .occlude()
            .w(px(360.))
            .max_h(viewport.height - px(64.))
            .p(px(12.))
            .gap(px(10.))
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }))
            .child(
                row()
                    .gap(px(8.))
                    .flex_none()
                    .child(icon(LAYERS, 18., p.accent))
                    .child(
                        text(
                            format!("{}  {count}", self.t("后台任务", "Background tasks")),
                            15.,
                            p.text,
                        )
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        p.icon_button("refresh-tasks", REFRESH)
                            .tooltip(p.tip(self.t("刷新", "Refresh")))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                // 状态直接来自 PTY 和 Hook，不另存一份可能过期的清单。
                                let live = ui.background_tasks().filter(|tab| tab.live()).count();
                                ui.show(
                                    format!("{}: {live}", ui.t("活动任务", "Active tasks")),
                                    cx,
                                );
                            })),
                    )
                    .child(p.icon_button("close-tasks", CROSS).on_click(cx.listener(
                        |ui, _, _, cx| {
                            ui.menu = None;
                            cx.notify();
                        },
                    ))),
            )
            .when(count == 0, |e| {
                e.child(
                    col()
                        .gap(px(8.))
                        .items_center()
                        .py(px(24.))
                        .child(icon(LAYERS, 28., p.muted))
                        .child(text(
                            self.t("当前没有后台任务", "No background tasks"),
                            14.,
                            p.text,
                        ))
                        .child(text(
                            self.t(
                                "右键终端标签转入后台，可在这里恢复。",
                                "Move tabs to the background to restore them here.",
                            ),
                            12.,
                            p.sub,
                        )),
                )
            })
            .when(count > 0, |e| {
                e.child(
                    col()
                        .id("tasks-scroll")
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(8.))
                        .children(self.background_tasks().map(|t| self.task_row(t, p, cx))),
                )
            });
        deferred(
            anchored()
                .position(gpui::point(px(x), at.y - px(18.)))
                .snap_to_window_with_margin(px(8.))
                .child(list),
        )
        .with_priority(2)
    }
}
