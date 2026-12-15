use super::{
    Workspace,
    reader::{self, Entry},
};
use crate::{editor::tool_icon, model::Tool, style::*};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, relative, rgb, uniform_list};
use std::ops::Range;

fn blank(label: &'static str, p: Theme) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .gap(px(9.))
        .p(px(16.))
        .child(icon(HISTORY, 24., p.muted))
        .child(text(label, 13., p.sub).line_height(px(21.)).text_center())
}

fn panel(p: Theme) -> Div {
    col()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .rounded_lg()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

impl Workspace {
    fn session_source_card(&self, tool: Tool, slot: usize, p: Theme, cx: &Context<Self>) -> Div {
        let dir = self.prefs.session_sources.get(tool);
        let stats = &self.sessions.index.stats[slot];
        let busy = self.picking || self.sessions.request.is_some();
        let label = if dir.is_some() {
            self.t("更换", "Change")
        } else {
            self.t("选择目录", "Choose folder")
        };
        let mut header = row()
            .gap(px(6.))
            .child(tool_icon(tool, p))
            .child(
                text(tool.label(), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                p.button(("pick-history-source", slot), label)
                    .h(px(27.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .when(dir.is_none(), |el| {
                        el.bg(rgb(p.active)).text_color(rgb(p.accent))
                    })
                    .when(busy, |el| el.opacity(0.5).cursor_default())
                    .when(!busy, |el| {
                        el.on_click(
                            cx.listener(move |ui, _, _, cx| ui.choose_history_source(tool, cx)),
                        )
                    }),
            );
        if dir.is_some() {
            header = header.child(
                p.icon_button(("remove-history-source", slot), TRASH)
                    .tooltip(p.tip(self.t(
                        "移除来源，不删除文件",
                        "Remove source without deleting files",
                    )))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.set_history_source(tool, None, cx)),
                    ),
            );
        }
        let card = panel(p)
            .flex_1()
            .gap(px(4.))
            .py(px(10.))
            .px(px(12.))
            .child(header);
        let Some(dir) = dir else {
            let prompt = if tool == Tool::Codex {
                self.t(
                    "选择 Codex 的 sessions 目录。",
                    "Select the Codex sessions folder.",
                )
            } else {
                self.t(
                    "选择 Claude 的 projects 目录。",
                    "Select the Claude projects folder.",
                )
            };
            return card.child(text(prompt, 12., p.sub).line_height(px(18.)));
        };
        let path = dir.display().to_string();
        let status = if stats.unavailable {
            self.t("目录不可访问或包含链接", "Folder inaccessible or linked")
                .to_owned()
        } else if busy && self.sessions.selected.is_none() {
            self.t("正在读取…", "Reading…").to_owned()
        } else {
            let label = if stats.shown == 1 {
                self.t("个会话", "session")
            } else {
                self.t("个会话", "sessions")
            };
            let mut report = format!("{} {label}", stats.shown);
            let children = self.sessions.index.related.len();
            if tool == Tool::Codex && children > 0 {
                let label = if children == 1 {
                    self.t("个子代理", "subagent")
                } else {
                    self.t("个子代理", "subagents")
                };
                report.push_str(&format!(" · {children} {label}"));
            }
            if stats.skipped > 0 {
                report.push_str(&format!(
                    " · {} {}",
                    self.t("跳过", "Skipped"),
                    stats.skipped
                ));
            }
            if stats.limited {
                report.push_str(self.t(" · 已达上限", " · Limit reached"));
            }
            report
        };
        card.child(
            row()
                .id(("history-path", slot))
                .tooltip(p.tip(path.clone()))
                .child(text(path, 12., p.sub).min_w_0().truncate()),
        )
        .child(text(status, 12., if stats.unavailable { p.red } else { p.muted }).truncate())
    }

    fn session_list_row(&self, item: &Entry, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.id;
        let active = self.sessions.selected == Some(id);
        let title = if item.title.is_empty() {
            self.t("本地会话", "Local session")
        } else {
            &item.title
        };
        let folder = item
            .cwd
            .as_deref()
            .map(crate::model::folder_name)
            .unwrap_or_else(|| self.t("未记录目录", "No folder recorded").to_owned());
        col().w_full().h(px(79.)).px(px(5.)).py(px(3.)).child(
            col()
                .id(("history-record", id))
                .size_full()
                .rounded_md()
                .gap(px(4.))
                .px(px(9.))
                .py(px(7.))
                .cursor_pointer()
                .when(active, |el| el.bg(rgb(p.active)))
                .when(!active, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                .child(
                    row()
                        .gap(px(5.))
                        .child(tool_icon(item.tool, p))
                        .when(item.parent_id.is_some(), |el| {
                            el.child(icon(BRANCH, 14., p.sub))
                        })
                        .when(item.agent_count > 0, |el| {
                            el.child(icon(BRANCH, 14., p.accent)).child(text(
                                item.agent_count.to_string(),
                                11.5,
                                p.accent,
                            ))
                        })
                        .child(text(&item.when, 11.5, p.sub).min_w_0().truncate()),
                )
                .child(
                    text(title, 13., if active { p.accent } else { p.text })
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                )
                .child(text(folder, 11.5, p.muted).truncate())
                .on_click(cx.listener(move |ui, _, _, cx| ui.preview_session(id, cx))),
        )
    }

    fn session_list(&self, p: Theme, cx: &Context<Self>) -> Div {
        panel(p)
            .w(relative(0.32))
            .min_w(px(190.))
            .max_w(px(370.))
            .flex_none()
            .child(
                uniform_list(
                    "local-history-items",
                    self.sessions.index.entries.len(),
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|index| ui.sessions.index.entries.get(index))
                            .map(|entry| ui.session_list_row(entry, p, cx))
                            .collect()
                    }),
                )
                .track_scroll(&self.sessions.list_scroll)
                .flex_1()
                .min_h_0(),
            )
    }

    fn session_preview(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions;
        let pane = panel(p).flex_1();
        let Some(item) = state.selected() else {
            return pane.child(blank(
                self.t(
                    "选择会话查看内容，也可按 ↑ ↓ 切换。",
                    "Select a conversation or use ↑ ↓.",
                ),
                p,
            ));
        };
        if self.agents.history_open() {
            return pane.child(self.agent_history(p, cx));
        }
        let path = item
            .cwd
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| {
                self.t("未记录工作目录", "No working folder recorded")
                    .to_owned()
            });
        let source = item
            .agent_source()
            .filter(|_| state.content.is_some() && state.review.is_none());
        let eligible = state.linking.is_none()
            && state.content.is_some()
            && state.review.is_none()
            && item.can_resume();
        let pane = pane.child(
            row()
                .flex_none()
                .h(px(40.))
                .px(px(12.))
                .gap(px(8.))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(tool_icon(item.tool, p))
                .child(text(path, 12., p.sub).min_w_0().flex_1().truncate())
                .when_some(source, |el, source| {
                    let link = state.linking.filter(|id| self.agent_can_link(*id, &source));
                    let agents = p.button("view-session-agents", self.t("子代理", "Agents"))
                        .h(px(27.))
                        .child(icon(BRANCH, 13., p.accent))
                        .when(item.agent_count > 0, |el| el.child(item.agent_count.to_string()))
                        .on_click(cx.listener({
                            let source = source.clone();
                            move |ui, _, _, cx| ui.view_agent_history(source.clone(), cx)
                        }));
                    el.child(agents).when_some(link, |el, id| {
                        el.child(p.button("attach-session-agents", self.t("关联终端", "Link tab"))
                            .h(px(27.))
                            .text_color(rgb(p.accent))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.link_agent_history(id, source.clone(), cx)
                            })))
                    })
                })
                .when(eligible, |el| {
                    el.child(
                        p.button("resume-session", self.t("继续会话", "Resume"))
                            .h(px(27.))
                            .text_color(rgb(p.accent))
                            .tooltip(p.tip(self.t(
                                "核对项目与供应商  Enter",
                                "Review project and provider  Enter",
                            )))
                            .on_click(cx.listener(|ui, _, _, cx| ui.review_resume(cx))),
                    )
                })
                .when(!eligible && state.linking.is_none() && state.review.is_none(), |el| {
                    el.child(p.badge(self.t("仅预览", "Preview only"))
                        .id("preview-only")
                        .tooltip(p.tip(if !item.native_source {
                            self.t("续聊需选择 CLI 原生历史目录：Codex sessions 或 Claude projects。",
                                "To resume, select your CLI’s own Codex sessions or Claude projects folder.")
                        } else {
                            self.t("需要可读取的会话、原生会话 ID 和项目路径。",
                                "Requires a readable conversation with a native ID and project path.")
                        })))
                }),
        );
        if let Some(review) = &state.review {
            return pane.child(self.resume_review(item, review, p, cx));
        }
        if let Some(error) = state.error {
            return pane.child(blank(error, p));
        }
        let Some(data) = &state.content else {
            return pane.child(blank(self.t("正在读取会话…", "Reading conversation…"), p));
        };
        if data.turns.is_empty() {
            return pane.child(blank(
                self.t(
                    "预览范围内没有可显示的用户或助手文本。",
                    "No user or assistant text in the preview range.",
                ),
                p,
            ));
        }
        let pane =
            if data.limited || data.malformed > 0 {
                pane.child(text(self.t(
                "部分内容已截断或跳过。最多显示末尾 4 MiB 内的 120 条消息。",
                "Some data was skipped or shortened. Up to 120 messages in the last 4 MiB."
            ),12.,p.accent).px(px(12.)).py(px(6.)).flex_none())
            } else {
                pane
            };
        let messages = col()
            .id(("history-preview", item.id))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(12.))
            .gap(px(11.))
            .children(data.turns.iter().map(|turn| {
                let (who, color) = if turn.user {
                    (self.t("用户", "You"), p.accent)
                } else {
                    (self.t("助手", "Assistant"), p.blue)
                };
                col()
                    .flex_none()
                    .min_w_0()
                    .gap(px(5.))
                    .rounded_md()
                    .px(px(10.))
                    .py(px(8.))
                    .when(turn.user, |el| el.bg(rgb(p.rail)))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(dot(color))
                            .child(text(who, 12., color).font_weight(FontWeight::SEMIBOLD)),
                    )
                    .child(
                        text(&turn.text, 13., p.text)
                            .line_height(px(20.))
                            .overflow_hidden(),
                    )
            }));
        pane.child(messages)
    }

    fn session_filter(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions;
        let mut filters = row()
            .gap(px(7.))
            .flex_none()
            .child(
                p.button("session-history-mode", self.t("最近会话", "Sessions"))
                    .h(px(30.))
                    .when(!state.reporting, |el| {
                        el.bg(rgb(p.active)).border_color(rgb(p.accent))
                    })
                    .on_click(cx.listener(|ui, _, _, cx| ui.show_session_usage(false, cx))),
            )
            .child(
                p.button("session-usage-mode", self.t("用量与费用", "Usage"))
                    .h(px(30.))
                    .when(state.reporting, |el| {
                        el.bg(rgb(p.active)).border_color(rgb(p.accent))
                    })
                    .on_click(cx.listener(|ui, _, _, cx| ui.show_session_usage(true, cx))),
            )
            .child(div().flex_1());
        if let Some(item) = state.project.and_then(|id| self.prefs.project(id)) {
            for scoped in [false, true] {
                let label = if scoped {
                    item.name.as_str()
                } else {
                    self.t("全部项目", "All projects")
                };
                let active = state.scoped == scoped;
                filters = filters.child(
                    p.button(("history-scope", scoped as usize), "")
                        .h(px(30.))
                        .px(px(9.))
                        .when(active, |el| {
                            el.bg(rgb(p.active)).border_color(rgb(p.accent))
                        })
                        .when(scoped, |el| el.child(icon(FOLDER, 13., p.muted)))
                        .child(
                            text(label, 12., if active { p.accent } else { p.text })
                                .max_w(px(112.))
                                .truncate(),
                        )
                        .tooltip(p.tip(if scoped {
                            item.path.display().to_string()
                        } else {
                            label.to_owned()
                        }))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.sessions.scoped != scoped {
                                ui.sessions.scoped = scoped;
                                ui.refresh_sessions(cx);
                            }
                        })),
                );
            }
        }
        filters.child(
            p.button("refresh-sessions", "")
                .h(px(30.))
                .px(px(9.))
                .child(icon(REFRESH, 14., p.sub))
                .child(self.t("刷新", "Refresh"))
                .tooltip(p.tip(self.t("重新读取所选目录  F5", "Reload selected sources  F5")))
                .on_click(cx.listener(|ui, _, _, cx| ui.refresh_sessions(cx))),
        )
    }

    pub fn sessions_page(&self, p: Theme, height: gpui::Pixels, cx: &Context<Self>) -> Div {
        let sessions = &self.sessions;
        let show_sources = height >= px(656.)
            || sessions.index.entries.is_empty()
            || (!sessions.reporting && sessions.review.is_none());
        let (title, hint) = if sessions.linking.is_some() {
            (
                self.t("子代理 · 关联主会话", "Subagents · Link a parent session"),
                self.t(
                    "选择当前项目和工具对应的主会话，点击「关联终端」。只读跟随，不启动新的进程。",
                    "Select the matching parent and click Link tab. Read-only; no new process.",
                ),
            )
        } else {
            (
                self.t("历史会话", "Session history"),
                self.t("从所选 JSONL 查看历史和用量。续聊由原生 CLI 处理，不回放终端。",
                    "Local JSONL history and usage. Resume via the native CLI, not terminal replay."),
            )
        };
        let heading = self
            .settings_heading(title, hint, p, cx)
            .when(show_sources, |el| {
                el.child(
                    row().items_start().gap(px(12.)).children(
                        reader::TOOLS
                            .into_iter()
                            .enumerate()
                            .map(|(slot, tool)| self.session_source_card(tool, slot, p, cx)),
                    ),
                )
            });
        let body = if self.prefs.session_sources.empty() {
            blank(
                self.t(
                    "请选择自己的 Codex 或 Claude 会话目录。",
                    "Select your own Codex or Claude history folder.",
                ),
                p,
            )
        } else if sessions.request.is_some() && sessions.index.entries.is_empty() {
            blank(self.t("正在读取本地历史…", "Reading local history…"), p)
        } else if sessions.index.entries.is_empty() {
            blank(
                sessions.error.unwrap_or_else(|| {
                    self.t(
                "没有匹配的会话。请检查来源目录或项目筛选后刷新。",
                "No matching sessions. Check source folders and project scope, then refresh."
            )
                }),
                p,
            )
        } else if sessions.reporting {
            self.usage_report(p, cx)
        } else {
            row()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .gap(px(12.))
                .child(self.session_list(p, cx))
                .child(self.session_preview(p, cx))
        };
        let caption=self.t(
            "每个来源按修改时间读取最近 80 个文件。项目按工作目录匹配，同路径项目共用结果。",
            "Up to 80 recent files per source. Projects with the same working folder share results.",
        );
        col().flex_1().min_h_0().child(heading).child(
            col()
                .flex_1()
                .min_h_0()
                .px(px(36.))
                .py(px(16.))
                .gap(px(10.))
                .child(self.session_filter(p, cx))
                .child(body)
                .child(text(caption, 11.5, p.muted).flex_none()),
        )
    }
}
