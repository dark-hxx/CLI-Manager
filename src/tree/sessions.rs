//! 侧栏「会话」视图：按项目分组纵向展示活跃终端的完整对话标题，
//! 与「项目」树共用顶部标题行，不增加额外垂直占位。
use super::*;
use crate::{settings::Event, workspace::Process};
use gpui::{Animation, AnimationExt};
use std::time::Duration;

fn group_sessions(ordered: &[(u64, u64)]) -> Vec<(u64, Vec<u64>)> {
    let mut groups: Vec<(u64, Vec<u64>)> = Vec::new();
    let mut index: HashMap<u64, usize> = HashMap::new();
    for &(tab_id, project_id) in ordered {
        if let Some(&slot) = index.get(&project_id) {
            groups[slot].1.push(tab_id);
        } else {
            let slot = groups.len();
            index.insert(project_id, slot);
            groups.push((project_id, vec![tab_id]));
        }
    }
    groups
}

impl Workspace {
    pub(super) fn active_session_count(&self) -> usize {
        self.tabs.iter().filter(|t| !t.parked).count()
    }

    pub(super) fn session_attention_color(&self, p: Theme) -> Option<u32> {
        let mut waiting = false;
        let mut failed = false;
        let mut failed_color = p.red;
        let mut finished = false;
        let mut unread = false;
        for tab in self.tabs.iter().filter(|t| !t.parked) {
            if !tab.live() {
                if matches!(&tab.process, Process::Open(s) if s.code() == Some(0)) {
                    continue;
                }
                failed = true;
                failed_color = p.red;
                continue;
            }
            match self.tab_hook_event(tab.id) {
                Some(Event::Waiting) => waiting = true,
                Some(Event::Failure) => {
                    failed = true;
                    failed_color = self.prefs.appearance.splits.failed_color;
                }
                Some(Event::Finished) => finished = true,
                _ if tab.unread => unread = true,
                _ => {}
            }
        }
        if waiting {
            Some(self.prefs.appearance.splits.attention_color)
        } else if failed {
            Some(failed_color)
        } else if finished {
            Some(self.prefs.appearance.splits.done_color)
        } else if unread {
            Some(p.green)
        } else {
            None
        }
    }

    fn ordered_session_pairs(&self) -> Vec<(u64, u64)> {
        let mut seen = HashSet::new();
        let mut pairs = Vec::new();
        for group in &self.desktop.groups {
            for id in group.tabs() {
                if seen.insert(id)
                    && let Some(tab) = self.tab(id)
                    && !tab.parked
                {
                    pairs.push((id, tab.project));
                }
            }
        }
        for tab in &self.tabs {
            if !tab.parked && seen.insert(tab.id) {
                pairs.push((tab.id, tab.project));
            }
        }
        pairs
    }

    fn empty_sessions(&self, p: Theme, cx: &Context<Self>) -> Div {
        col()
            .flex_grow(1.)
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .text_center()
            .px(px(14.))
            .py(px(32.))
            .gap(px(8.))
            .child(div().opacity(0.4).child(p.symbol(symbols::TERMINAL, 40.)))
            .child(
                text(
                    self.t("暂无活跃会话", "No active sessions"),
                    14.,
                    p.text,
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(
                    self.t(
                        "从项目列表启动终端后，活跃对话会显示在这里。",
                        "Launch a terminal from Projects to see active conversations here.",
                    ),
                    12.,
                    p.muted,
                )
                .line_height(px(19.5)),
            )
            .child(
                p.primary("sessions-browse-projects")
                    .mt(px(8.))
                    .h(px(32.))
                    .px(px(12.))
                    .child(self.t("查看项目", "Browse projects"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.set_sidebar_mode(SidebarMode::Projects, cx);
                    })),
            )
    }

    pub(super) fn sessions_panel(
        &self,
        inset: f32,
        dense: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let ordered = self.ordered_session_pairs();
        let groups = group_sessions(&ordered);
        let list = col()
            .id("sidebar-sessions")
            .track_scroll(&self.preferences.session_scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(inset))
            .pt(px(if dense { 4. } else { 6. }))
            .pb(px(10.))
            .when(groups.is_empty(), |el| el.child(self.empty_sessions(p, cx)))
            .children(groups.into_iter().enumerate().map(|(group_idx, (project_id, tab_ids))| {
                let project = self.prefs.project(project_id);
                let proj_name = project
                    .map(|pr| pr.name.clone())
                    .unwrap_or_else(|| self.t("未知项目", "Unknown project").to_owned());
                let can_add = project.is_some() && self.tabs.len() < 32;
                let header = row()
                    .h(px(26.))
                    .px(px(6.))
                    .gap(px(6.))
                    .items_center()
                    .when(group_idx > 0, |el| el.mt(px(8.)))
                    .when_some(project, |el, proj| {
                        el.child(node_icon(
                            false,
                            proj.color,
                            proj.icon.as_deref(),
                            proj.tool,
                            p,
                        ))
                    })
                    .child(
                        text(proj_name, 11.5, p.sub)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap(),
                    )
                    .when(can_add, |el| {
                        el.child(
                            row()
                                .id(("session-group-new", project_id))
                                .size(px(20.))
                                .flex_none()
                                .rounded(px(5.))
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .when(self.tree_hover_enabled(cx), |btn| {
                                    btn.tooltip(p.tree_tip(
                                        self.t("在此项目新开终端", "New terminal in project"),
                                    ))
                                })
                                .child(p.tree_icon(ADD, 11., p.muted))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.new_terminal(project_id, cx);
                                })),
                        )
                    });
                let rows = col()
                    .ml(px(11.))
                    .pl(px(8.))
                    .border_l_1()
                    .border_color(rgb(mix(p.bg, p.line, 55)))
                    .gap(px(2.))
                    .children(tab_ids.into_iter().filter_map(|id| {
                        let tab = self.tab(id)?;
                        let active = !self.file_pane_visible() && self.desktop.focus() == Some(id);
                        let hook = tab.live().then(|| self.tab_hook_event(id)).flatten();
                        let mark = if !tab.live() {
                            match &tab.process {
                                Process::Open(s) if s.code() == Some(0) => p.muted,
                                _ => p.red,
                            }
                        } else {
                            match hook {
                                Some(Event::Running) => 0x8b5cf6,
                                Some(Event::Waiting) => {
                                    self.prefs.appearance.splits.attention_color
                                }
                                Some(Event::Finished) => self.prefs.appearance.splits.done_color,
                                Some(Event::Failure) => self.prefs.appearance.splits.failed_color,
                                Some(Event::Interrupted | Event::SessionStart) => 0x565f89,
                                _ if tab.unread => p.green,
                                _ => p.accent,
                            }
                        };
                        let fill = if active { p.active } else { p.bg };
                        let indicator = row()
                            .size(px(14.))
                            .rounded_full()
                            .justify_center()
                            .flex_none()
                            .bg(rgb(mix(fill, mark, 18)))
                            .child(dot(mark).size(px(8.)));
                        let indicator = if matches!(hook, Some(Event::Waiting | Event::Running)) {
                            indicator
                                .with_animation(
                                    ("sidebar-cli-phase", id),
                                    Animation::new(Duration::from_millis(1600))
                                        .repeat()
                                        .with_max_fps(if self.prefs.appearance.low_memory {
                                            8.
                                        } else {
                                            20.
                                        })
                                        .with_easing(hook_expansion),
                                    |el, t| el.opacity(1. - 0.45 * t),
                                )
                                .into_any_element()
                        } else {
                            indicator.into_any_element()
                        };
                        let show_tool_icon =
                            tab.is_plugin() || project.and_then(|pr| pr.tool) != Some(tab.tool);
                        let ink = if active { p.text } else { mix(p.bg, p.text, 82) };
                        let title = self.tab_title(tab);
                        let tip = match project {
                            Some(pr) => format!("{title}\n{}", pr.path.display()),
                            None => title.clone(),
                        };
                        let close_bg = if active { p.active } else { p.hover };
                        Some(
                            row()
                                .id(("sidebar-session", id))
                                .group("session-row")
                                .relative()
                                .flex_none()
                                .h(px(if dense { 28. } else { 32. }))
                                .px(px(7.))
                                .gap(px(6.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .when(active, |el| el.bg(rgb(p.active)))
                                .when(!active, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                                .when(self.tree_hover_enabled(cx), |el| {
                                    el.tooltip(p.tree_tip(tip))
                                })
                                .child(indicator)
                                .when(show_tool_icon, |el| {
                                    el.child(Self::tab_icon(
                                        tab,
                                        Theme {
                                            text: ink,
                                            sub: ink,
                                            ..p
                                        },
                                    ))
                                })
                                .child(
                                    text(title, 12., ink)
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .whitespace_nowrap(),
                                )
                                .child(
                                    row()
                                        .id(("sidebar-session-close", id))
                                        .absolute()
                                        .right(px(4.))
                                        .size(px(20.))
                                        .rounded_full()
                                        .justify_center()
                                        .bg(rgb(close_bg))
                                        .invisible()
                                        .group_hover("session-row", |s| s.visible())
                                        .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 18))))
                                        .child(p.status(symbols::X, 12., mix(p.bg, p.text, 65)))
                                        .when(self.tree_hover_enabled(cx), |btn| {
                                            btn.tooltip(p.tip(self.t("关闭会话", "Close session")))
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            cx.stop_propagation();
                                            ui.close_strip_item(id, true, cx);
                                        })),
                                )
                                .on_mouse_down(
                                    MouseButton::Middle,
                                    cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        ui.close_strip_item(id, true, cx);
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        ui.open_strip_menu(id, true, e.position, cx);
                                    }),
                                )
                                .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                    ui.page = Page::Desk;
                                    ui.select_tab(id, cx);
                                    if e.click_count() == 2
                                        && let Some(tab) = ui.tab(id)
                                    {
                                        ui.rename_tab(id, ui.tab_title(tab), cx);
                                    }
                                })),
                        )
                    }));
                col().child(header).child(rows)
            }));
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(scroll_flash(
                "session-scrollbar",
                &self.preferences.session_scroll,
                p,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_sessions_preserves_project_and_tab_order() {
        assert!(group_sessions(&[]).is_empty());
        let grouped = group_sessions(&[(10, 2), (11, 1), (12, 2), (13, 3), (14, 1)]);
        assert_eq!(grouped, vec![(2, vec![10, 12]), (1, vec![11, 14]), (3, vec![13])]);
    }
}
