use super::{Conversation, HISTORY, Pane, Workspace};
use crate::{model::Tool, style::*};
use gpui::{Context, Div, FontWeight, MouseButton, div, prelude::*, px, rgb};

impl Workspace {
    fn select_child(&mut self, owner: u64, index: usize, cx: &mut Context<Self>) {
        let Some(pane) = self.agents.panes.get_mut(&owner) else {
            return;
        };
        let Some(child) = pane.items.get(index) else {
            return;
        };
        if pane.selected.as_ref() != Some(&child.id) {
            self.agents.conversation = Conversation::default();
        }
        pane.select(child.id.clone());
        pane.scroll
            .set_offset(gpui::point(px(-(index as f32) * 139.), px(0.)));
        cx.notify();
    }

    fn agent_step(&mut self, id: u64, back: bool, cx: &mut Context<Self>) {
        let Some(pane) = self.agents.panes.get(&id) else {
            return;
        };
        let count = pane.items.len();
        if count < 2 {
            return;
        }
        let current = pane
            .items
            .iter()
            .position(|child| Some(&child.id) == pane.selected.as_ref())
            .unwrap_or_default();
        self.select_child(id, (current + if back { count - 1 } else { 1 }) % count, cx);
    }

    pub(crate) fn agent_history_key(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        match name {
            "escape" => self.agents.clear_history(),
            "left" | "right" => self.agent_step(HISTORY, name == "left", cx),
            "f5" => {
                if let Some(pane) = self.agents.panes.get_mut(&HISTORY) {
                    pane.refresh();
                }
            }
            "enter" => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn agent_read_key(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(id) = self.agent_owner() {
            match name {
                "escape" => {
                    self.agents.reading = false;
                    self.preedit.clear();
                }
                "left" | "right" => self.agent_step(id, name == "left", cx),
                "f5" => {
                    if let Some(pane) = self.agents.panes.get_mut(&id) {
                        pane.refresh();
                    }
                }
                _ => return,
            }
            cx.notify();
        }
    }

    pub(crate) fn agent_parent_exited(&mut self, id: u64) {
        self.agents.channels.remove(&id);
        if let Some(pane) = self.agents.panes.get_mut(&id) {
            if pane.open {
                // 保留最后一次有证据的内容，不把父进程退出误标成每个子任务完成。
                pane.refresh();
                pane.closing = None;
                pane.manual = true;
            } else {
                self.agents.remove(id);
            }
        }
    }

    pub(crate) fn agent_toggle(&self, p: Theme, cx: &Context<Self>) -> Div {
        let Some(tab) = self.agent_owner().and_then(|id| self.tab(id)) else {
            return div();
        };
        let id = tab.id;
        let pane = self.agents.panes.get(&id);
        if pane.is_none()
            && (!tab.live()
                || !(matches!(tab.tool, Tool::Codex | Tool::Claude)
                    || (tab.tool.is_shell() && tab.tool != Tool::Wsl)))
        {
            return div();
        }
        let open = pane.is_some_and(|s| s.open);
        let count = pane.map_or(0, |s| s.items.len());
        let hint = if open {
            self.t(
                "收起子代理，不停止任务",
                "Hide subagents without stopping them",
            )
        } else if pane.is_some() {
            self.t("显示子代理转录", "Show subagents")
        } else {
            self.t("子代理 · 关联主会话", "Subagents · Link a parent session")
        };
        row().child(
            row()
                .id("toggle-subagents")
                .h(px(28.))
                .px(px(7.))
                .gap(px(5.))
                .cursor_pointer()
                .rounded_md()
                .when(open, |el| el.bg(rgb(p.active)))
                .hover(move |el| el.bg(rgb(p.hover)))
                .child(icon(
                    BRANCH,
                    16.,
                    if open || count > 0 { p.accent } else { p.sub },
                ))
                .when(count > 0, |el| {
                    el.child(text(count.to_string(), 12., p.accent))
                })
                .tooltip(p.tip(hint))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if open {
                        ui.hide_agents(id, cx);
                    } else if let Some(pane) = ui.agents.panes.get_mut(&id) {
                        pane.manual = true;
                        pane.open = true;
                        pane.closing = None;
                        pane.refresh();
                        cx.notify();
                    } else {
                        ui.pick_agent_parent(id, cx);
                    }
                })),
        )
    }

    fn hide_agents(&mut self, id: u64, cx: &mut Context<Self>) {
        if id == HISTORY {
            self.agents.clear_history();
        } else if let Some(pane) = self.agents.panes.get_mut(&id) {
            pane.hide();
        }
        self.agents.reading = false;
        cx.notify();
    }

    pub(crate) fn with_agent_pane(
        &self,
        terminal: Div,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Some(id) = self.agent_owner() else {
            return terminal;
        };
        let Some(pane) = self.agents.panes.get(&id).filter(|w| w.open) else {
            return terminal;
        };
        let narrow = width < 780.;
        row()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_stretch()
            .when(narrow || pane.vertical, |el| el.flex_col())
            .bg(rgb(p.line))
            .gap(px(2.))
            .child(terminal)
            .child(self.agent_panel(id, pane, narrow, p, cx))
    }

    pub(crate) fn agent_history(&self, p: Theme, cx: &Context<Self>) -> Div {
        self.agents
            .panes
            .get(&HISTORY)
            .map_or_else(div, |pane| self.agent_panel(HISTORY, pane, true, p, cx))
    }

    fn child_tabs(&self, id: u64, pane: &Pane, p: Theme, cx: &Context<Self>) -> Div {
        let selected = pane.selected.as_ref();
        let mut tabs = row()
            .id("child-tabs")
            .track_scroll(&pane.scroll)
            .overflow_x_scroll()
            .min_w_0()
            .flex_1()
            .h_full();
        let mut seen = std::collections::HashMap::<String, usize>::new();
        for (i, child) in pane.items.iter().enumerate() {
            let active = selected == Some(&child.id);
            let mut label = if child.name != child.id {
                child.name.clone()
            } else if let Some(role) = pane.roles.get(&child.id) {
                role.clone()
            } else if child.id.len() > 10 {
                format!("{}…", child.id.chars().take(10).collect::<String>())
            } else {
                child.id.clone()
            };
            let count = seen.entry(label.clone()).or_default();
            *count += 1;
            if *count > 1 {
                label.push_str(&format!(" #{count}"));
            }
            let nested = !child.ancestors.is_empty();
            let color = if pane.ended(child) {
                p.muted
            } else if id == HISTORY {
                p.blue
            } else {
                p.green
            };
            let tip = format!("{}\n{}  →  {}", label, child.parent, child.id);
            tabs = tabs.child(
                row()
                    .id(("agent-tab", i))
                    .flex_none()
                    .w(px(139.))
                    .h_full()
                    .px(px(10.))
                    .gap(px(6.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(rgb(if active { p.accent } else { p.panel }))
                    .when(active, |el| el.bg(rgb(p.hover)))
                    .hover(move |el| el.bg(rgb(p.hover)))
                    .child(div().size(px(6.)).flex_none().bg(rgb(color)).rounded_full())
                    .when(nested, |el| el.child(icon(BRANCH, 12., p.muted)))
                    .child(
                        text(label, 12., if active { p.text } else { p.sub })
                            .min_w_0()
                            .truncate(),
                    )
                    .tooltip(p.tip(tip))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.select_child(id, i, cx))),
            );
        }
        let arrow = |back: bool| {
            p.icon_button(
                if back { "agent-prev" } else { "agent-next" },
                if back { BACK } else { ARROW },
            )
            .tooltip(p.tip(if back {
                self.t("上一个子代理", "Previous agent")
            } else {
                self.t("下一个子代理", "Next agent")
            }))
            .on_click(cx.listener(move |ui, _, _, cx| ui.agent_step(id, back, cx)))
        };
        row()
            .h(px(32.))
            .flex_none()
            .min_w_0()
            .bg(rgb(p.panel))
            .child(tabs)
            .when(pane.items.len() > 1, |el| {
                el.child(arrow(true)).child(arrow(false))
            })
    }

    fn agent_panel(&self, id: u64, pane: &Pane, narrow: bool, p: Theme, cx: &Context<Self>) -> Div {
        let history = id == HISTORY;
        let live = self.tab(id).is_some_and(|t| t.live());
        let status = if pane.error {
            self.t("读取失败", "Unavailable")
        } else if pane.selected().is_some_and(|item| pane.ended(item)) {
            self.t("已结束", "Ended")
        } else if history {
            self.t("历史", "History")
        } else if !live {
            self.t("主会话已退出", "Parent exited")
        } else if pane.items.is_empty() {
            self.t("等待中", "Waiting")
        } else {
            self.t("跟随中", "Watching")
        };
        let header = row()
            .h(px(36.))
            .flex_none()
            .min_w_0()
            .gap(px(6.))
            .px(px(8.))
            .bg(rgb(p.rail))
            .child(icon(BRANCH, 15., p.accent))
            .child(
                text(
                    format!(
                        "{} · {}",
                        self.t("子代理 · 只读", "Agents · Read-only"),
                        pane.source.tool.label()
                    ),
                    13.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w_0()
                .truncate()
                .id("agent-parent")
                .tooltip(p.tip(format!(
                    "{} · {}",
                    self.t("主会话", "Parent"),
                    pane.source.parent
                ))),
            )
            .child(text(status, 11.5, if pane.error { p.red } else { p.sub }).truncate())
            .when(pane.limited, |el| {
                el.child(text(self.t("部分", "Partial"), 11., p.accent))
            })
            .when(live, |el| {
                el.child(
                    p.icon_button("agent-link", crate::style::HISTORY)
                        .tooltip(p.tip(self.t("重新关联主会话", "Link another parent")))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.pick_agent_parent(id, cx))),
                )
            })
            .when(!history && !narrow, |el| {
                el.child(
                    p.icon_button(
                        "agent-split",
                        if pane.vertical { SPLIT } else { SPLIT_DOWN },
                    )
                    .tooltip(p.tip(self.t("切换分屏方向", "Toggle split direction")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(pane) = ui.agents.panes.get_mut(&id) {
                            pane.vertical = !pane.vertical;
                        }
                        cx.notify();
                    })),
                )
            })
            .child(
                p.icon_button("agent-refresh", REFRESH)
                    .tooltip(p.tip(self.t("刷新子代理  F5", "Refresh  F5")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(pane) = ui.agents.panes.get_mut(&id) {
                            pane.refresh();
                        }
                        cx.notify();
                    })),
            )
            .child(
                p.icon_button("agent-close", if history { BACK } else { CROSS })
                    .tooltip(p.tip(if history {
                        self.t("返回主会话  Esc", "Back to parent  Esc")
                    } else {
                        self.t("收起只读窗格", "Hide read-only pane")
                    }))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.hide_agents(id, cx))),
            );
        let mut area = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(header)
            .when(!pane.items.is_empty(), |el| {
                el.child(self.child_tabs(id, pane, p, cx))
            });
        if let Some(transcript) = self
            .active_transcript()
            .filter(|t| !t.messages.is_empty() && !pane.error)
        {
            area = area.child(self.conversation(transcript, p, cx));
        } else {
            let caption = if pane.error {
                self.t(
                    "无法核验主会话或转录路径，请检查来源后刷新。",
                    "Cannot verify this transcript. Check the source and refresh.",
                )
            } else if pane.loading {
                self.t("正在读取子代理…", "Reading subagents…")
            } else if !pane.items.is_empty() {
                self.t("暂无可显示的完整消息", "No complete messages to display")
            } else if history || !live {
                self.t(
                    "此会话暂无可核验的子代理记录",
                    "No verified subagents for this session",
                )
            } else {
                self.t(
                    "等待子代理写入第一条完整消息…",
                    "Waiting for the first complete message…",
                )
            };
            area = area.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(9.))
                    .px(px(12.))
                    .child(icon(BRANCH, 23., p.muted))
                    .child(text(caption, 12.5, p.sub)),
            );
        }
        if history {
            return area;
        }
        area.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ui, _, _, cx| {
                ui.agents.reading = true;
                ui.preedit.clear();
                if let Some(pane) = ui.agents.panes.get_mut(&id) {
                    pane.manual = true;
                    pane.closing = None;
                }
                cx.notify();
            }),
        )
        .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
            if ui.agents.reading {
                ui.agents.reading = false;
                cx.notify();
            }
        }))
    }
}
