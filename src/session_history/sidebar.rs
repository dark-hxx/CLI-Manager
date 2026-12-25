use super::*;
use crate::{editor::tool_icon, style::*};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Div, FontWeight, ListAlignment, MouseButton,
    MouseDownEvent, Pixels, anchored, deferred, div, list, point, px, rgb, size,
};

#[derive(Clone, Copy)]
pub(super) enum Row {
    Group(&'static str),
    Session { id: u64, index: usize, child: bool },
}

impl Row {
    pub(super) fn id(&self) -> Option<u64> {
        match self {
            Self::Group(_) => None,
            Self::Session { id, .. } => Some(*id),
        }
    }
}

struct Calendar {
    today: String,
    yesterday: String,
    monday: String,
}

impl Calendar {
    fn new(day: jiff::civil::Date) -> Self {
        let monday = day
            .checked_sub(jiff::Span::new().days(i64::from(day.weekday().to_monday_zero_offset())))
            .unwrap_or(day);
        Self {
            today: day.to_string(),
            yesterday: day.yesterday().unwrap_or(day).to_string(),
            monday: monday.to_string(),
        }
    }
    fn group(&self, date: &str) -> usize {
        let Some(day) = date.get(..10) else { return 4 };
        if day >= self.today.as_str() {
            0
        } else if day == self.yesterday {
            1
        } else if day >= self.monday.as_str() {
            2
        } else if day.get(..7) == self.today.get(..7) {
            3
        } else {
            4
        }
    }
}

pub(super) fn format_history_title(raw: &str, lang: crate::model::Language) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\[Image\s*#(\d+)\]|<image>").expect("valid image regex")
    });
    let count = re.find_iter(raw).count();
    if count == 0 {
        return raw.to_owned();
    }
    if count == 1 {
        return re.replace(raw, lang.t("[图片]", "[Image]")).into_owned();
    }
    let mut seq = 0usize;
    re.replace_all(raw, |caps: &regex::Captures| {
        seq += 1;
        let label = caps
            .get(1)
            .map(|m| m.as_str().to_owned())
            .unwrap_or_else(|| seq.to_string());
        match lang {
            crate::model::Language::Chinese => format!("[图片{label}]"),
            crate::model::Language::English => format!("[Image {label}]"),
        }
    })
    .into_owned()
}

impl Workspace {
    pub(super) fn history_title(&self, e: &Entry) -> String {
        self.prefs
            .history_notes
            .get(&e.id)
            .map(|m| {
                if m.alias.is_empty() {
                    &m.generated.title
                } else {
                    &m.alias
                }
            })
            .filter(|title| !title.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                if e.title.is_empty() {
                    self.t("本地会话", "Local session").into()
                } else {
                    format_history_title(&e.title, self.prefs.lang)
                }
            })
    }

    fn history_match(&self, e: &Entry, query: &str) -> bool {
        let s = &self.sessions;
        let note = self.prefs.history_notes.get(&e.id);
        if !self.in_history_scope(e) || s.favorites && !note.is_some_and(|m| m.favorite) {
            return false;
        }
        query.is_empty()
            || s.hits.contains_key(&e.id)
            || e.title.to_lowercase().contains(query)
            || e.native_id
                .as_ref()
                .is_some_and(|id| id.to_lowercase().contains(query))
            || note.is_some_and(|m| {
                m.alias.to_lowercase().contains(query)
                    || m.generated.title.to_lowercase().contains(query)
                    || m.tags.iter().any(|t| t.to_lowercase().contains(query))
            })
    }

    pub(super) fn rebuild_history_rows(&mut self) {
        let s = &self.sessions;
        let query = s.global.query.trim().to_lowercase();
        let calendar = Calendar::new(jiff::Zoned::now().date());
        let headings = [
            self.t("今天", "Today"),
            self.t("昨天", "Yesterday"),
            self.t("本周", "This Week"),
            self.t("本月", "This Month"),
            self.t("更早", "Earlier"),
        ];
        let mut children = HashMap::<u64, Vec<(usize, &Entry)>>::new();
        for (i, e) in s.index.related.iter().enumerate() {
            if let Some(root) = e.root_id
                && self.history_match(e, &query)
            {
                children.entry(root).or_default().push((i, e));
            }
        }
        let mut rows = Vec::new();
        let mut last = None;
        for (index, e) in s.index.entries.iter().enumerate() {
            let matched = self.history_match(e, &query);
            let related = children.get(&e.id);
            if !matched && related.is_none() {
                continue;
            }
            let group = calendar.group(&e.when);
            if last != Some(group) {
                rows.push(Row::Group(headings[group]));
                last = Some(group);
            }
            if matched {
                rows.push(Row::Session {
                    id: e.id,
                    index,
                    child: false,
                });
            }
            if let Some(items) = related
                && (!matched || !query.is_empty() || s.favorites || s.expanded.contains(&e.id))
            {
                rows.extend(items.iter().map(|(index, child)| Row::Session {
                    id: child.id,
                    index: *index,
                    child: true,
                }));
            }
        }
        let s = &mut self.sessions;
        let visible: HashSet<_> = rows.iter().filter_map(Row::id).collect();
        s.checked.retain(|id| visible.contains(id));
        s.list = Some(ListState::new(rows.len(), ListAlignment::Top, px(220.)));
        s.rows = rows;
    }

    pub(super) fn history_sidebar(
        &self,
        width: f32,
        height: Pixels,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let s = &self.sessions;
        let inner_width = (width - 24.).max(180.);
        let cli_width = (inner_width - 111.).max(110.);
        let tool_open = s.picker == Some(Picker::Tool);
        let project_open = s.picker == Some(Picker::Project);
        let control = |id: &'static str, glyph, color, background| {
            row()
                .id(id)
                .size(px(30.))
                .flex_none()
                .justify_center()
                .rounded(px(10.))
                .bg(rgb(background))
                .border_1()
                .border_color(rgb(crate::settings::mix(background, color, 28)))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(crate::settings::mix(background, color, 12))))
                .child(icon(glyph, 14., color))
        };
        let project_open = matches!(s.picker, Some((Picker::Project, _)));
        let header = col()
            .flex_none()
            .p(px(12.))
            .gap(px(9.))
            .bg(rgb(p.bg))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(
                                row()
                                    .id("history-cli")
                                    .w_full()
                                    .h(px(38.))
                                    .px(px(12.))
                                    .gap(px(9.))
                                    .rounded(px(11.))
                                    .bg(rgb(p.panel))
                                    .border_1()
                                    .border_color(rgb(if tool_open { p.accent } else { p.line }))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .when_some(s.tool, |r, tool| r.child(tool_icon(tool, p)))
                                    .when_some(s.adapter, |r, kind| r.child(kind.icon(p)))
                                    .child(
                                        text(
                                            s.adapter.map_or_else(
                                                || self.history_tool_name(s.tool),
                                                |k| k.label(),
                                            ),
                                            13.,
                                            p.text,
                                        )
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                    )
                                    .child(icon(
                                        if tool_open { "ChevronUp" } else { DOWN },
                                        13.,
                                        p.sub,
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ui, _, _, cx| {
                                            cx.stop_propagation();
                                            if tool_open {
                                                ui.sessions.blur_controls();
                                                cx.notify();
                                            } else {
                                                ui.pick_history(Picker::Tool, cx);
                                            }
                                        }),
                                    ),
                            )
                            .when(tool_open, |el| {
                                el.child(
                                    div().absolute().left_0().top_0().child(
                                        deferred(
                                            anchored()
                                                .position_mode(AnchoredPositionMode::Local)
                                                .attach(
                                                    Bounds::new(
                                                        Default::default(),
                                                        size(px(cli_width), px(38.)),
                                                    ),
                                                    Anchor::BottomLeft,
                                                )
                                                .offset(point(px(0.), px(4.)))
                                                .snap_to_window_with_margin(px(8.))
                                                .child(self.history_tool_menu(
                                                    cli_width.max(204.),
                                                    height,
                                                    p,
                                                    cx,
                                                )),
                                        )
                                        .with_priority(3),
                                    ),
                                )
                            }),
                    )
                    .child(
                        control("history-refresh", REFRESH, p.accent, p.active)
                            .tooltip(p.tip(self.t("刷新索引  F5", "Refresh index  F5")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.refresh_sessions(cx))),
                    )
                    .child(
                        control("history-settings", GEAR, p.accent, p.active)
                            .tooltip(p.tip(self.t("管理历史来源", "Manage sources")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_history_sources(cx))),
                    )
                    .child(
                        control("history-close", CROSS, 0xffffff, 0xd92d35)
                            .tooltip(p.tip(self.t("关闭会话历史  Esc", "Close history  Esc")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Desk, cx))),
                    ),
            )
            .child(self.history_field(
                Field::Global,
                self.t(
                    "全局搜索（标题/消息/标签/ID）",
                    "Find title, messages, tags, ID",
                ),
                p,
                cx,
            ))
            .when_some(
                s.progress.filter(|_| s.indexed.is_none()),
                |el, (done, total)| {
                    el.child(text(
                        format!(
                            "{} {done}/{total}",
                            self.t("正在建立历史索引", "Indexing sessions")
                        ),
                        11.,
                        p.sub,
                    ))
                },
            )
            .when(s.progress.is_some() && s.indexed.is_some(), |el| {
                el.child(text(
                    self.t("正在后台更新索引…", "Updating index in background…"),
                    11.,
                    p.sub,
                ))
            })
            .when(s.searching.is_some(), |el| {
                el.child(text(
                    self.t("正在搜索消息…", "Searching messages…"),
                    11.,
                    p.sub,
                ))
            })
            .when(
                s.partial
                    || s.index
                        .stats
                        .iter()
                        .any(|i| i.unavailable || i.skipped > 0 || i.limited),
                |el| {
                    el.child(text(
                        self.t(
                            "部分记录不可用或读取受限",
                            "Some records are unavailable or limited",
                        ),
                        11.,
                        p.accent,
                    ))
                },
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .child(
                        row()
                            .w_full()
                            .id("history-project")
                            .h(px(36.))
                            .gap(px(6.))
                            .rounded(px(11.))
                            .px(px(12.))
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.line))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(match s.project.and_then(|id| self.prefs.project(id)) {
                                Some(pr) => crate::tree::node_icon(
                                    false,
                                    pr.color,
                                    pr.icon.as_deref(),
                                    pr.default_app(),
                                    p,
                                ),
                                None => crate::tree::node_icon(true, None, None, None, p),
                            })
                            .child(text(self.t("项目来源", "Project"), 11., p.sub).flex_none())
                            .child(
                                text(
                                    s.project
                                        .and_then(|id| self.prefs.project(id))
                                        .map_or(self.t("全部项目", "All projects"), |p| {
                                            p.name.as_str()
                                        }),
                                    13.,
                                    p.text,
                                )
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                            )
                            .child(icon(DOWN, 13., p.sub))
                            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                if project_open {
                                    ui.sessions.blur_controls();
                                    cx.notify();
                                } else {
                                    ui.pick_history(Picker::Project, e.position(), cx)
                                }
                            })),
                    )
                    .when(project_open, |el| {
                        el.child(self.history_project_menu(width - 24., p, cx))
                    }),
            )
            .child(self.history_selection_bar(p, cx));
        let mut body = col()
            .w(px(width))
            .h_full()
            .flex_none()
            .min_h_0()
            .bg(rgb(p.panel))
            .child(header);
        if let Some(scroll) = &s.list
            && !s.rows.is_empty()
        {
            let cards = list(
                scroll.clone(),
                cx.processor(move |ui, index: usize, _, cx| {
                    match ui.sessions.rows.get(index).copied() {
                        Some(Row::Group(title)) => text(title, 12., p.sub)
                            .font_weight(FontWeight::SEMIBOLD)
                            .h(px(30.))
                            .px(px(12.))
                            .pt(px(6.))
                            .bg(rgb(p.bg))
                            .into_any_element(),
                        Some(Row::Session { index, child, .. }) => {
                            let entries = if child {
                                &ui.sessions.index.related
                            } else {
                                &ui.sessions.index.entries
                            };
                            entries
                                .get(index)
                                .map(|e| ui.history_card(e, child, p, cx))
                                .unwrap_or_else(div)
                                .into_any_element()
                        }
                        None => div().into_any_element(),
                    }
                }),
            )
            .flex_1()
            .min_w_0()
            .h_full();
            body = body.child(scroll::pane("history-scroll", scroll.clone(), cards, p));
        } else if s.progress.is_none() && s.searching.is_none() {
            let message = if self.prefs.session_sources.empty() {
                self.t("尚未启用历史来源", "No sources enabled")
            } else {
                self.t("没有匹配的会话", "No matching sessions")
            };
            body = body.child(p.panel_message(SEARCH, message, p.muted));
        }
        body
    }

    fn history_selection_bar(&self, p: Theme, cx: &Context<Self>) -> Div {
        let s = &self.sessions;
        let line = row().gap(px(5.)).justify_between();
        if s.batch {
            return line
                .child(
                    p.button("history-select-all", self.t("全选", "All"))
                        .h(px(28.))
                        .px(px(7.))
                        .on_click(cx.listener(|ui, _, _, cx| ui.select_history_all(cx))),
                )
                .child(
                    p.button("history-batch-action", self.t("删除", "Delete"))
                        .text_color(rgb(p.red))
                        .h(px(28.))
                        .px(px(7.))
                        .child(format!("({})", s.checked.len()))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.request_archive(ui.sessions.checked.clone(), cx)
                        })),
                )
                .child(
                    p.icon_button("history-batch-end", CROSS)
                        .tooltip(p.tip(self.t("取消", "Cancel")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.end_history_batch(cx))),
                );
        }
        line.child(
            p.icon_button("history-favorites", FAVORITE)
                .bg(rgb(if s.favorites { p.active } else { p.hover }))
                .tooltip(p.tip(self.t("仅收藏", "Favorites only")))
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.sessions.favorites = !ui.sessions.favorites;
                    ui.change_history_scope(cx);
                })),
        )
        .child(
            p.icon_button("history-usage", SLIDERS)
                .bg(rgb(p.hover))
                .tooltip(p.tip(self.t("用量与费用", "Usage and costs")))
                .on_click(cx.listener(|ui, _, _, cx| ui.show_session_usage(true, cx))),
        )
        .child(div().flex_1())
        .when(super::ARCHIVE_AVAILABLE, |bar| {
            bar.child(
                p.button("history-batch", self.t("批量选择", "Select"))
                    .h(px(28.))
                    .px(px(8.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.sessions.batch = true;
                        ui.sessions.field = None;
                        cx.notify();
                    })),
            )
        })
    }

    fn history_card(&self, e: &Entry, child: bool, p: Theme, cx: &Context<Self>) -> Div {
        let s = &self.sessions;
        let id = e.id;
        let active = s.selected == Some(id);
        let checked = s.checked.contains(&id);
        let favorite = self
            .prefs
            .history_notes
            .get(&id)
            .is_some_and(|n| n.favorite);
        let expanded = s.expanded.contains(&id);
        let title = self.history_title(e);
        let mut card = col()
            .id(("session-card", id))
            .group("session-card")
            .flex_1()
            .min_w_0()
            .px(px(11.))
            .py(px(11.))
            .gap(px(7.))
            .rounded(px(if child { 8. } else { 13. }))
            .border_1()
            .border_color(rgb(if checked { p.accent } else { p.line }))
            .bg(rgb(if checked {
                p.active
            } else if active {
                crate::settings::mix(p.panel, p.text, 8)
            } else if child {
                p.bg
            } else {
                p.panel
            }))
            .cursor_pointer()
            .when(!active, |el| el.hover(move |s| s.bg(rgb(p.hover))))
            .on_click(cx.listener(move |ui, _, _, cx| ui.select_history(id, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.pick_history(Picker::Menu(id, e.position), cx)
                }),
            );
        let heading = row()
            .gap(px(6.))
            .w_full()
            .when(s.batch && e.deletable(), |r| {
                r.child(icon(
                    if checked { CHECK } else { GRID },
                    14.,
                    if checked { p.accent } else { p.muted },
                ))
            })
            .when(e.agent_count > 0, |r| {
                r.child(
                    p.icon_button(("expand-agents", id), if expanded { DOWN } else { CHEVRON })
                        .size(px(18.))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            if !ui.sessions.expanded.remove(&id) {
                                ui.sessions.expanded.insert(id);
                            }
                            ui.rebuild_history_rows();
                            ui.reveal_history_row(id);
                            cx.notify();
                        })),
                )
            })
            .child(
                e.adapter
                    .map_or_else(|| tool_icon(e.tool, p), |k| k.icon(p)),
            )
            .when(child, |r| r.child(icon(BRANCH, 12., p.sub)))
            .child(
                text(&title, 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id(("session-title", id))
                    .tooltip(p.tip(title)),
            )
            .when(favorite, |r| r.child(icon(FAVORITE, 12., p.accent)))
            .when(e.agent_count > 0, |r| {
                r.child(p.badge(format!(
                    "{} {}",
                    e.agent_count,
                    self.t("个子会话", "children")
                )))
            })
            .when(
                super::ARCHIVE_AVAILABLE && !s.batch && e.deletable(),
                |r| {
                    r.child(
                        p.icon_button(("archive", id), CROSS)
                            .size(px(18.))
                            .opacity(0.45)
                            .group_hover("session-card", |s| s.opacity(1.))
                            .tooltip(p.tip(self.t("删除会话", "Delete session")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.request_archive(HashSet::from([id]), cx);
                            })),
                    )
                },
            );
        let clock = "Clock";
        let bubble = "MessageSquare";
        card = card.child(heading).child(
            row()
                .gap(px(5.))
                .pl(px(if e.agent_count > 0 { 24. } else { 0. }))
                .child(icon(clock, 11., p.muted))
                .child(text(e.when.get(5..).unwrap_or(&e.when), 11., p.sub))
                .child(icon(bubble, 11., p.muted))
                .child(
                    text(
                        format!(
                            "{}{} {}",
                            e.display_count(),
                            if e.partial { "+" } else { "" },
                            self.t("条消息", "messages")
                        ),
                        11.,
                        p.sub,
                    )
                    .truncate(),
                ),
        );
        if let Some(hit) = s.hits.get(&id) {
            card = card.child(text(hit, 11., p.sub).w_full().truncate())
        }
        row()
            .pl(px(8.))
            .pr(px(3.))
            .py(px(4.))
            .w_full()
            .items_stretch()
            .when(child, |r| {
                r.child(
                    row()
                        .w(px(33.))
                        .justify_center()
                        .child(div().w(px(1.)).my(px(-4.)).self_stretch().bg(rgb(p.line)))
                        .child(div().w(px(10.)).h(px(1.)).bg(rgb(p.line)))
                        .child(dot(p.muted)),
                )
            })
            .child(card)
    }

    pub(super) fn reveal_history_row(&self, id: u64) {
        if let Some(list) = &self.sessions.list
            && let Some(index) = self.sessions.rows.iter().position(|r| r.id() == Some(id))
        {
            if list.viewport_bounds().size.height > px(0.) {
                list.scroll_to_reveal_item(index);
            } else {
                // 首次布局前视口高为零，按像素 reveal 会把选中的卡片滚出屏幕。
                list.scroll_to(gpui::ListOffset {
                    item_ix: index.saturating_sub(1),
                    offset_in_item: px(0.),
                });
            }
        }
    }
}

#[test]
fn calendar_groups_cross_month_and_year() {
    let days = Calendar::new(jiff::civil::date(2026, 1, 2));
    assert_eq!(days.group("2026-01-02 09:12"), 0);
    assert_eq!(days.group("2026-01-01 13:00"), 1);
    assert_eq!(days.group("2025-12-31 09:45"), 2);
    assert_eq!(days.group("2025-12-25 18:12"), 4);
}

#[test]
fn image_title_normalization_matches_single_and_multi() {
    use crate::model::Language::{Chinese, English};
    assert_eq!(format_history_title("[Image #1] 1. gpui", Chinese), "[图片] 1. gpui");
    assert_eq!(format_history_title("[Image #1] 1. gpui", English), "[Image] 1. gpui");
    assert_eq!(
        format_history_title("[Image #1][Image #2] 导入", Chinese),
        "[图片1][图片2] 导入"
    );
    assert_eq!(
        format_history_title("[Image #1][Image #2] Import", English),
        "[Image 1][Image 2] Import"
    );
    assert_eq!(format_history_title("<image> 问题", Chinese), "[图片] 问题");
    assert_eq!(format_history_title("<image> <image> two", Chinese), "[图片1] [图片2] two");
    assert_eq!(format_history_title("plain title", Chinese), "plain title");
}
