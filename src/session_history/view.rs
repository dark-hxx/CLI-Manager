use super::*;
use crate::{editor::tool_icon, style::*};
use gpui::{CursorStyle, Div, FontWeight, MouseButton, MouseDownEvent, div, px, rgb};
use transcript::View;

impl Workspace {
    pub(crate) fn history_workspace(
        &self,
        p: Theme,
        width: f32,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let s = &self.sessions;
        let narrow = width < 710.;
        let list_width = f32::from(self.prefs.history_width)
            .clamp(240., 540.)
            .min((width - 448.).max(240.));
        let mut panel = row()
            .size_full()
            .p(px(6.))
            .items_stretch()
            .min_w_0()
            .min_h_0();
        if s.reporting {
            return panel.child(
                col()
                    .size_full()
                    .rounded_xl()
                    .bg(rgb(p.panel))
                    .gap(px(14.))
                    .p(px(16.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(p.icon_button("back-history", BACK).on_click(
                                cx.listener(|ui, _, _, cx| ui.show_session_usage(false, cx)),
                            ))
                            .child(
                                text(self.t("用量与费用", "Usage and costs"), 16., p.text)
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(if s.progress.is_some() {
                        text(
                            self.t("正在建立历史索引…", "Indexing sessions…"),
                            13.,
                            p.sub,
                        )
                    } else if s.index.entries.is_empty() {
                        self.history_empty(p, cx)
                    } else {
                        self.usage_report(p, cx)
                    }),
            );
        }
        let mut body = row()
            .size_full()
            .min_w_0()
            .min_h_0()
            .rounded(px(16.))
            .overflow_hidden()
            .bg(rgb(p.bg))
            .items_stretch();
        if !narrow || !s.narrow_detail {
            body = body.child(self.history_sidebar(
                if narrow {
                    (width - 12.).max(230.)
                } else {
                    list_width
                },
                p,
                cx,
            ));
        }
        if !narrow {
            body = body.child(
                div()
                    .w(px(5.))
                    .flex_none()
                    .h_full()
                    .id("resize-history")
                    .border_l_1()
                    .border_color(rgb(p.line))
                    .when(s.resize.is_some(), |el| el.bg(rgb(p.accent)))
                    .hover(move |d| d.bg(rgb(p.accent)))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            ui.sessions.resize = Some((e.position.x.into(), list_width));
                            cx.notify();
                        }),
                    ),
            );
        }
        if !narrow || s.narrow_detail {
            let inner = if narrow {
                width - 12.
            } else {
                width - list_width - 17.
            };
            let detail = col().flex_1().min_w_0().min_h_0().overflow_hidden();
            body = body.child(detail.child(if self.agents.history_open() {
                self.agent_history(p, cx)
            } else if let Some(item) = s.selected() {
                self.history_detail(item, inner, narrow, p, cx)
            } else {
                self.history_empty(p, cx)
            }));
        }
        panel = panel.child(body);
        panel.children(self.history_popup(p, height, cx))
    }

    fn history_empty(&self, p: Theme, cx: &Context<Self>) -> Div {
        let indexing = self.sessions.progress.is_some();
        let searching = self.sessions.searching.is_some();
        let empty = self.prefs.session_sources.empty();
        let no_results = self.sessions.rows.is_empty();
        col()
            .size_full()
            .p(px(20.))
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                row()
                    .size(px(54.))
                    .justify_center()
                    .rounded(px(15.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(p.symbol(symbols::HISTORY, 25.)),
            )
            .child(
                text(
                    if indexing {
                        self.t("正在建立历史索引…", "Indexing history…")
                    } else if searching {
                        self.t("正在搜索会话…", "Searching sessions…")
                    } else if empty {
                        self.t("还没有启用历史来源", "No history sources enabled")
                    } else if no_results {
                        self.t("试试其他筛选条件", "Try a different filter")
                    } else {
                        self.t("从列表选择会话", "Select a session")
                    },
                    14.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .when(!indexing && !searching, |d| {
                d.child(
                    text(
                        if empty {
                            self.t(
                                "未检测到可用的本机历史目录。可在设置中启用 Codex 或 Claude，或手动选择其他目录。",
                                "No usable local history folder was detected. Enable Codex or Claude in settings, or choose another folder.",
                            )
                        } else {
                            self.t(
                                "可切换项目或 CLI，使用全局搜索定位消息。",
                                "Switch project or CLI, or search across sessions.",
                            )
                        },
                        12.,
                        p.sub,
                    )
                    .text_center(),
                )
                .child(
                    p.button("open-sources", self.t("历史会话设置", "History settings"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_history_sources(cx))),
                )
            })
    }

    fn history_detail(
        &self,
        e: &Entry,
        width: f32,
        narrow: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = e.id;
        let s = &self.sessions;
        let folder = e
            .cwd
            .as_deref()
            .map(crate::model::folder_name)
            .unwrap_or_default();
        let title = self.history_title(e);
        let heading = row()
            .min_w_0()
            .flex_1()
            .gap(px(6.))
            .when(narrow, |r| {
                r.child(p.icon_button("history-list", BACK).on_click(cx.listener(
                    |ui, _, _, cx| {
                        ui.sessions.narrow_detail = false;
                        ui.sessions.field = None;
                        cx.notify();
                    },
                )))
            })
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(5.))
                    .child(
                        text(&title, 15., p.text)
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .id("current-session-title")
                            .tooltip(p.tip(title)),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                e.adapter
                                    .map_or_else(|| tool_icon(e.tool, p), |k| k.icon(p)),
                            )
                            .child(
                                text(
                                    format!(
                                        "{} · {folder} · {} {}",
                                        e.adapter.map_or_else(|| e.tool.command(), |k| k.id()),
                                        self.t("更新于", "Updated"),
                                        e.when
                                    ),
                                    12.,
                                    p.sub,
                                )
                                .truncate(),
                            ),
                    ),
            );
        let actions = self.history_detail_actions(e, p, cx);
        let roomy = width >= 570.;
        let mut ids = row().gap(px(8.)).min_w_0();
        if let Some(sid) = &e.native_id {
            ids = ids
                .child(
                    text(format!("sessionId: {sid}"), 11.5, p.sub)
                        .bg(rgb(p.panel))
                        .px(px(7.))
                        .py(px(3.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .rounded_md()
                        .min_w_0()
                        .truncate()
                        .id("native-id")
                        .tooltip(p.tip(sid.clone())),
                )
                .child(
                    p.button("copy-session-id", "")
                        .bg(rgb(p.panel))
                        .border_0()
                        .h(px(27.))
                        .px(px(8.))
                        .text_color(rgb(p.accent))
                        .child(icon(COPY, 13., p.accent))
                        .child(self.t("复制ID", "Copy ID"))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.copy_history_id(id, cx))),
                );
        }
        ids = ids.child(
            p.button("reveal-session", "")
                .bg(rgb(p.panel))
                .border_0()
                .h(px(27.))
                .px(px(8.))
                .text_color(rgb(p.accent))
                .child(icon(FOLDER, 13., p.accent))
                .child(self.t("打开文件", "Show file"))
                .tooltip(p.tip(e.path().display().to_string()))
                .on_click(cx.listener(move |ui, _, _, cx| ui.reveal_history_file(id, cx))),
        );
        let edit = row()
            .gap(px(8.))
            .child(
                self.history_field(
                    Field::Alias,
                    self.t("会话别名（重命名）", "Session alias"),
                    p,
                    cx,
                )
                .flex_1(),
            )
            .child(
                self.history_field(
                    Field::Tags,
                    self.t("标签，逗号分隔", "Comma-separated tags"),
                    p,
                    cx,
                )
                .flex_1(),
            )
            .child(
                p.primary("save-history-note")
                    .h(px(30.))
                    .px(px(10.))
                    .child(self.t("保存", "Save"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.save_history_note(cx))),
            );
        let (position, count) = s.transcript.matches();
        let search = col()
            .rounded(px(11.))
            .bg(rgb(crate::settings::mix(p.panel, p.text, 7)))
            .when(!roomy, |area| area.flex_row().items_center())
            .pr(px(6.))
            .child(
                self.history_field(Field::Local, self.t("会话内搜索", "Find in session"), p, cx)
                    .when(!roomy, |field| field.flex_1()),
            )
            .child(
                row()
                    .justify_end()
                    .gap(px(6.))
                    .pb(px(3.))
                    .child(
                        p.icon_button("history-up", "ArrowUp")
                            .size(px(24.))
                            .tooltip(p.tip(self.t("上一个  Shift+Enter", "Previous  Shift+Enter")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.transcript_jump(false, cx))),
                    )
                    .child(
                        p.icon_button("history-down", "ArrowDown")
                            .size(px(24.))
                            .tooltip(p.tip(self.t("下一个  Enter", "Next  Enter")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.transcript_jump(true, cx))),
                    )
                    .child(text(
                        if count == 0 {
                            "0".into()
                        } else {
                            format!("{position}/{count}")
                        },
                        11.,
                        p.sub,
                    )),
            );
        col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(
                col()
                    .id("history-details-header")
                    .max_h(gpui::relative(0.57))
                    .overflow_y_scroll()
                    .flex_none()
                    .gap(px(if roomy { 8. } else { 5. }))
                    .p(px(if roomy { 14. } else { 9. }))
                    .child(heading.w_full().flex_none())
                    .child(ids.flex_none())
                    .child(actions)
                    .child(edit.flex_none())
                    .child(search.flex_none()),
            )
            .child(self.history_tabs(p, cx))
            .child(self.transcript_body(p, cx))
    }

    fn history_detail_actions(&self, e: &Entry, p: Theme, cx: &Context<Self>) -> Div {
        let s = &self.sessions;
        let id = e.id;
        let ready = s.transcript.ready();
        let eligible = e.can_resume()
            && ready
            && s.linking.is_none()
            && s.progress.is_none()
            && !self.history_writing();
        let star = self
            .prefs
            .history_notes
            .get(&id)
            .is_some_and(|n| n.favorite);
        let action = |name: &'static str, label: &'static str, glyph: &'static str, color: u32| {
            p.button(name, "")
                .h(px(28.))
                .px(px(8.))
                .gap(px(5.))
                .bg(rgb(p.panel))
                .border_0()
                .rounded(px(10.))
                .text_size(px(12.))
                .text_color(rgb(color))
                .child(icon(glyph, 13., color))
                .child(label)
        };
        let mut actions = row()
            .gap(px(6.))
            .flex_wrap()
            .flex_none()
            .when(e.adapter.is_none(), |r| {
                r.child(
                    action(
                        "history-resume",
                        self.t("继续对话", "Resume"),
                        TERMINAL,
                        p.accent,
                    )
                    .bg(rgb(p.active))
                    .border_1()
                    .border_color(rgb(crate::settings::mix(p.active, p.accent, 48)))
                    .shadow_sm()
                    .when(eligible, |b| {
                        b.on_click(cx.listener(|ui, _, _, cx| {
                            ui.sessions.blur_controls();
                            ui.resume_selected(cx)
                        }))
                        .tooltip(p.tip(self.t(
                            "在新标签继续，使用项目当前的供应商与环境",
                            "Opens a new tab with the project's current provider and environment",
                        )))
                    })
                    .when(!eligible, |b| {
                        b.opacity(0.48).cursor_default().tooltip(p.tip(self.t(
                            "需可用的原生主会话、CLI 与项目路径",
                            "Requires a verified native main session and project path",
                        )))
                    }),
                )
            })
            .child(self.naming_button(e.id, p, cx))
            .child(
                action(
                    "history-prompts",
                    self.t("历史Prompt", "Prompts"),
                    COPY,
                    p.green,
                )
                .on_click(cx.listener(|ui, _, _, cx| ui.transcript_view(View::Prompts, cx))),
            )
            .child(
                action("history-diff", "Diff", BRANCH, p.red)
                    .on_click(cx.listener(|ui, _, _, cx| ui.transcript_view(View::Changes, cx))),
            )
            .child(
                action(
                    "favorite",
                    if star {
                        self.t("已收藏", "Starred")
                    } else {
                        self.t("收藏", "Favorite")
                    },
                    FAVORITE,
                    p.accent,
                )
                .on_click(cx.listener(move |ui, _, _, cx| ui.favorite_session(id, cx))),
            );
        if let Some(source) = e.agent_source().filter(|_| ready) {
            if let Some(tab) = s.linking.filter(|tab| self.agent_can_link(*tab, &source)) {
                actions = actions.child(
                    action(
                        "link-history",
                        self.t("关联终端", "Link tab"),
                        TERMINAL,
                        p.blue,
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.link_agent_history(tab, source.clone(), cx)
                    })),
                );
            } else {
                actions = actions.child(
                    action("history-agents", self.t("子代理", "Agents"), BRANCH, p.sub).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            ui.sessions.blur_controls();
                            ui.view_agent_history(source.clone(), cx)
                        }),
                    ),
                );
            }
        }
        actions
    }

    fn history_tabs(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tr = &self.sessions.transcript;
        let current = tr.view();
        row()
            .px(px(12.))
            .pb(px(10.))
            .gap(px(5.))
            .flex_none()
            .flex_wrap()
            .border_b_1()
            .border_color(rgb(p.line))
            .children(View::TABS.into_iter().enumerate().map(|(i, view)| {
                let on = current == view;
                p.button(("history-tab", i), view.label(self))
                    .h(px(29.))
                    .px(px(9.))
                    .text_size(px(12.))
                    .rounded(px(10.))
                    .bg(rgb(if on { p.active } else { p.panel }))
                    .text_color(rgb(if on { p.accent } else { p.text }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_color(rgb(if on {
                        crate::settings::mix(p.active, p.accent, 55)
                    } else {
                        p.panel
                    }))
                    .when(on, |button| button.shadow_sm())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.sessions.field = None;
                        ui.transcript_view(view, cx);
                    }))
            }))
            .child(div().flex_1())
            .when(current.sortable(), |el| {
                el.child(
                    p.button("history-order", "")
                        .h(px(28.))
                        .px(px(7.))
                        .bg(rgb(p.hover))
                        .child(icon(
                            if tr.descending() {
                                "ArrowDownWideNarrow"
                            } else {
                                "ArrowUpWideNarrow"
                            },
                            13.,
                            p.sub,
                        ))
                        .child(if tr.descending() {
                            self.t("倒序", "Newest")
                        } else {
                            self.t("正序", "Oldest")
                        })
                        .on_click(cx.listener(|ui, _, _, cx| ui.transcript_sort(cx))),
                )
            })
    }
}
