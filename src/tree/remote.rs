//! 侧栏「远程主机」分区，与「已置顶」「本机」共用 `chrome.rs`、`TreeMetrics`
//! 和原生 `floating_menu`。只读 `self.remote`，绝不触碰 `prefs.projects` 或 `local_fs.rs`。
use super::*;
use crate::{
    plugins::remote_terminal::TerminalOpenMode,
    remote::{RemoteHost, RemoteHostState, RemoteProject, parse_remote_tool},
    workspace::Confirm,
};
use gpui::{Pixels, Point, Stateful, anchored, deferred, relative};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteMenu {
    Host {
        plugin_id: String,
        host_id: String,
    },
    Project {
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
    },
}

fn state_color(state: RemoteHostState, p: Theme) -> u32 {
    match state {
        RemoteHostState::Online => p.green,
        RemoteHostState::Connecting => 0xe7c54e,
        RemoteHostState::Offline => p.muted,
        RemoteHostState::AuthRevoked | RemoteHostState::Incompatible => p.red,
    }
}

fn state_label<'a>(state: RemoteHostState, zh: bool) -> &'a str {
    match (state, zh) {
        (RemoteHostState::Online, true) => "在线",
        (RemoteHostState::Online, false) => "Online",
        (RemoteHostState::Connecting, true) => "连接中",
        (RemoteHostState::Connecting, false) => "Connecting",
        (RemoteHostState::Offline, true) => "离线",
        (RemoteHostState::Offline, false) => "Offline",
        (RemoteHostState::AuthRevoked, true) => "已撤权",
        (RemoteHostState::AuthRevoked, false) => "Revoked",
        (RemoteHostState::Incompatible, true) => "不兼容",
        (RemoteHostState::Incompatible, false) => "Incompatible",
    }
}

fn default_tool_id(proj: &RemoteProject) -> String {
    if let Some(ref pref) = proj.default_tool
        && !pref.is_empty()
        && (proj.available_tools.is_empty() || proj.available_tools.iter().any(|t| &t.id == pref))
    {
        return pref.clone();
    }
    proj.available_tools
        .iter()
        .find(|t| !t.is_cli)
        .or_else(|| proj.available_tools.first())
        .map(|t| t.id.clone())
        .unwrap_or_else(|| "bash".into())
}

#[derive(Default)]
struct RemoteFolderNode<'a> {
    subfolders: Vec<(String, RemoteFolderNode<'a>)>,
    projects: Vec<&'a RemoteProject>,
}

impl<'a> RemoteFolderNode<'a> {
    fn insert(&mut self, path: &[String], proj: &'a RemoteProject) {
        if let Some((head, tail)) = path.split_first() {
            if let Some((_, child)) = self.subfolders.iter_mut().find(|(n, _)| n == head) {
                child.insert(tail, proj);
            } else {
                let mut child = RemoteFolderNode::default();
                child.insert(tail, proj);
                self.subfolders.push((head.clone(), child));
            }
        } else {
            self.projects.push(proj);
        }
    }

    fn count_projects(&self) -> usize {
        self.projects.len()
            + self
                .subfolders
                .iter()
                .map(|(_, c)| c.count_projects())
                .sum::<usize>()
    }
}

fn build_remote_tree(projects: &[RemoteProject]) -> RemoteFolderNode<'_> {
    let mut root = RemoteFolderNode::default();
    for p in projects {
        root.insert(&p.group, p);
    }
    root
}

fn matches_remote_tab(
    tab: &crate::workspace::Tab,
    plugin_id: &str,
    host_id: &str,
    remote_project_id: &str,
) -> bool {
    tab.remote.as_ref().is_some_and(|meta| {
        meta.plugin_id == plugin_id
            && meta.host_id == host_id
            && meta.remote_project_id == remote_project_id
    })
}

fn active_project_stats(
    tabs: &[crate::workspace::Tab],
    plugin_id: &str,
    host_id: &str,
    remote_project_id: &str,
    remote_session_count: usize,
) -> (usize, bool, Option<u64>) {
    let mut live_tabs = 0usize;
    let mut unread = false;
    let mut first_live = None;
    for tab in tabs {
        if matches_remote_tab(tab, plugin_id, host_id, remote_project_id) {
            if tab.unread {
                unread = true;
            }
            if tab.live() {
                live_tabs += 1;
                if first_live.is_none() {
                    first_live = Some(tab.id);
                }
            }
        }
    }
    (remote_session_count.max(live_tabs), unread, first_live)
}

impl Workspace {
    pub(crate) fn open_remote_menu(
        &mut self,
        menu: RemoteMenu,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.popup(0, position, cx);
        if let Some(active) = &mut self.menu {
            active.remote = Some(menu);
        }
    }

    pub(super) fn remote_section(
        &self,
        width: f32,
        metrics: &TreeMetrics,
        expand_full: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let zh = self.lang() == crate::model::Language::Chinese;
        let dense = self.prefs.appearance.dense;
        let narrow = width < 210.;
        let hosts = self.remote.hosts();
        let collapsed = self.remote.section_collapsed;

        let header = chrome::section_header(
            "remote-section-header",
            collapsed,
            p.tree_icon(GLOBE, 14., p.accent),
            self.t("远程主机", "Remote"),
            self.prefs.appearance.counts.then_some((hosts.len(), None)),
            dense,
            metrics.inset,
            p,
        )
        .on_click(cx.listener(|ui, _, _, cx| {
            ui.remote.section_collapsed = !ui.remote.section_collapsed;
            cx.notify();
        }));

        if collapsed {
            return col()
                .flex_none()
                .pt(px(if dense { 2. } else { 4. }))
                .child(header);
        }

        let mut list = col()
            .id("remote-section-list")
            .track_scroll(&self.remote_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .when(expand_full, |el| el.flex_1())
            .px(px(metrics.inset))
            .pt(px(if dense { 2. } else { 4. }))
            .pb(px(6.));
        for (plugin_id, host) in hosts {
            let edit = self.tree_edit.as_ref().filter(|e| {
                e.remote
                    .as_ref()
                    .is_some_and(|(pid, hid)| *pid == plugin_id && *hid == host.host_id)
            });
            list = if let Some(edit) = edit {
                list.child(self.remote_host_editor(edit, metrics, p, cx))
            } else {
                list.child(self.remote_host_row(&plugin_id, &host, zh, narrow, metrics, p, cx))
            };
            if host.state == RemoteHostState::Online
                && !self.remote.is_host_collapsed(&plugin_id, &host.host_id)
            {
                let tree = build_remote_tree(self.remote.projects_for(&plugin_id, &host.host_id));
                self.push_remote_tree_rows(
                    &mut list, &plugin_id, &host, &tree, "", 1, metrics, p, cx,
                );
            }
        }

        col()
            .min_h_0()
            .pt(px(if dense { 2. } else { 4. }))
            .when(expand_full, |el| el.flex_1())
            .when(!expand_full, |el| el.flex_none().max_h(relative(0.45)))
            .child(header)
            .child(
                col()
                    .relative()
                    .min_h_0()
                    .when(expand_full, |el| el.flex_1())
                    .child(list)
                    .child(scroll_flash("remote-scrollbar", &self.remote_scroll, p)),
            )
    }

    pub(crate) fn rename_remote_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .remote
            .find_host(&plugin_id, &host_id)
            .map(|h| h.label.clone())
        else {
            return;
        };
        self.reset_input();
        self.remote.section_collapsed = false;
        self.tree_edit = Some(TreeEdit {
            line: Line::from_text(name),
            tab: None,
            rename: None,
            parent: None,
            remote: Some((plugin_id, host_id)),
        });
        cx.notify();
    }

    fn remote_host_editor(
        &self,
        edit: &TreeEdit,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let layout = metrics.layout(0, true, false, 0);
        row()
            .id("remote-host-rename")
            .flex_none()
            .h(px(metrics.height))
            .gap(px(6.))
            .ml(px(layout.margin))
            .pl(px(layout.padding))
            .pr(px(6.))
            .child(p.status(symbols::SERVER, 15., p.sub))
            .child(
                self.line_field(
                    &edit.line,
                    self.t("留空恢复电脑名", "Blank restores the computer name"),
                    p,
                    cx,
                )
                .h(px(28.))
                .rounded_lg(),
            )
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.tree_edit = None;
                ui.preedit.clear();
                cx.notify();
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_host_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        zh: bool,
        narrow: bool,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let host_id = host.host_id.clone();
        let pid_toggle = plugin_id.to_owned();
        let hid_toggle = host.host_id.clone();
        let pid_conn = plugin_id.to_owned();
        let hid_conn = host.host_id.clone();
        let pid_menu = plugin_id.to_owned();
        let hid_menu = host.host_id.clone();
        let pid_more = plugin_id.to_owned();
        let hid_more = host.host_id.clone();
        let is_online = host.state == RemoteHostState::Online;
        let is_collapsed = self.remote.is_host_collapsed(plugin_id, &host.host_id);
        let can_connect = matches!(host.state, RemoteHostState::Offline);
        let hover_actions = self.tree_hover_enabled(cx);
        let dense = self.prefs.appearance.dense;
        let light = self.prefs.light;
        let base = chrome::sidebar_base(light, p);
        let font_size = if dense { 11. } else { 12. };
        let proj_count = self.remote.projects_for(plugin_id, &host.host_id).len();
        let show_count = is_online && proj_count > 0 && self.prefs.appearance.counts;
        let target = self.menu.as_ref().and_then(|m| m.remote.as_ref()).is_some_and(
            |m| matches!(m, RemoteMenu::Host { plugin_id: mp, host_id: mh } if mp == plugin_id && mh == &host.host_id),
        );
        let layout = metrics.layout(0, true, !narrow, if show_count { proj_count } else { 0 });
        let dot_color = state_color(host.state, p);
        let tip = match &host.error {
            Some(err) => format!(
                "{} · {} · {} · {}\n{}",
                host.endpoint_hint,
                host.fingerprint_short,
                host.os.badge(),
                state_label(host.state, zh),
                err
            ),
            None => format!(
                "{} · {} · {} · {}",
                host.endpoint_hint,
                host.fingerprint_short,
                host.os.badge(),
                state_label(host.state, zh)
            ),
        };
        let shell = chrome::RowShellSpec::new(
            true,
            is_online && !is_collapsed,
            target,
            dense,
            light,
            metrics,
            layout,
        );

        chrome::tree_row_shell(
            gpui::SharedString::from(format!("remote-host:{plugin_id}:{host_id}")),
            shell,
            p,
        )
        .child(
            row()
                .w(px(TreeMetrics::ARROW))
                .flex_none()
                .justify_center()
                .when(is_online, |el| {
                    el.child(p.tree_icon(if is_collapsed { CHEVRON } else { DOWN }, 12., p.muted))
                }),
        )
        .child(
            row()
                .size(px(19.))
                .relative()
                .flex_none()
                .justify_center()
                .child(p.status(
                    symbols::SERVER,
                    15.,
                    if is_online { p.sub } else { p.muted },
                ))
                .child(
                    div()
                        .absolute()
                        .right(px(0.))
                        .bottom(px(0.))
                        .size(px(6.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(base))
                        .bg(rgb(dot_color)),
                ),
        )
        .child(
            row()
                .flex_1()
                .min_w_0()
                .gap(px(layout.label_gap))
                .child(
                    text(
                        host.label.clone(),
                        font_size,
                        if is_online { p.sub } else { p.muted },
                    )
                    .id(gpui::SharedString::from(format!(
                        "remote-host-label:{plugin_id}:{host_id}"
                    )))
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate()
                    .when(hover_actions, |el| el.tooltip(p.tree_tip(tip))),
                )
                .when(!narrow, |el| {
                    el.child(
                        chrome::row_chip(
                            gpui::SharedString::from(format!(
                                "remote-host-os:{plugin_id}:{host_id}"
                            )),
                            None,
                            false,
                            light,
                            p,
                        )
                        .child(text(host.os.badge(), 10., p.muted).flex_none()),
                    )
                }),
        )
        .child(
            chrome::quiet_status_slot(hover_actions)
                .when(show_count, |el| el.child(count_chip(proj_count, None, p)))
                .when(!is_online, |el| {
                    el.child(
                        text(state_label(host.state, zh), 10., dot_color)
                            .flex_none()
                            .truncate(),
                    )
                }),
        )
        .when(hover_actions, |el| {
            let act_id = gpui::SharedString::from(format!("remote-host-act:{plugin_id}:{host_id}"));
            let more_id =
                gpui::SharedString::from(format!("remote-host-more:{plugin_id}:{host_id}"));
            el.child(
                chrome::quick_action_slot(metrics.end)
                    .when(is_online || can_connect, |slot| {
                        let glyph = if is_online { STOP } else { PLAY };
                        let tint = if is_online { p.red } else { 0x34c759 };
                        let action_tip = if is_online {
                            self.t("断开连接", "Disconnect")
                        } else {
                            self.t("连接主机", "Connect host")
                        };
                        slot.child(
                            row()
                                .id(act_id)
                                .size(px(22.))
                                .rounded_md()
                                .justify_center()
                                .hover(move |s| s.bg(rgb(p.panel)))
                                .tooltip(p.tree_tip(action_tip))
                                .child(p.tree_icon(glyph, 13., tint))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    cx.stop_propagation();
                                    if is_online {
                                        ui.remote_disconnect_host(
                                            pid_conn.clone(),
                                            hid_conn.clone(),
                                            cx,
                                        );
                                    } else {
                                        ui.remote_connect_host(
                                            pid_conn.clone(),
                                            hid_conn.clone(),
                                            cx,
                                        );
                                    }
                                })),
                        )
                    })
                    .child(
                        p.icon_button(more_id, MORE)
                            .size(px(22.))
                            .tooltip(p.tree_tip(self.t("更多操作", "More actions")))
                            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                ui.open_remote_menu(
                                    RemoteMenu::Host {
                                        plugin_id: pid_more.clone(),
                                        host_id: hid_more.clone(),
                                    },
                                    e.position(),
                                    cx,
                                );
                            })),
                    ),
            )
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                ui.open_remote_menu(
                    RemoteMenu::Host {
                        plugin_id: pid_menu.clone(),
                        host_id: hid_menu.clone(),
                    },
                    e.position,
                    cx,
                );
            }),
        )
        .on_click(cx.listener(move |ui, _, _, cx| {
            if is_online {
                ui.remote.toggle_host(&pid_toggle, &hid_toggle);
                cx.notify();
            } else if can_connect {
                ui.remote_connect_host(pid_toggle.clone(), hid_toggle.clone(), cx);
            }
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn push_remote_tree_rows(
        &self,
        list: &mut Stateful<Div>,
        plugin_id: &str,
        host: &RemoteHost,
        node: &RemoteFolderNode<'_>,
        prefix: &str,
        level: usize,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) {
        let mut cur = std::mem::replace(list, div().id("tmp-remote"));
        for (name, child) in &node.subfolders {
            let path_key = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let collapsed = self
                .remote
                .is_folder_collapsed(plugin_id, &host.host_id, &path_key);
            let count = child.count_projects();
            let dense = self.prefs.appearance.dense;
            let light = self.prefs.light;
            let show_count = self.prefs.appearance.counts && count > 0;
            let layout = metrics.layout(level, true, false, if show_count { count } else { 0 });
            let shell =
                chrome::RowShellSpec::new(true, !collapsed, false, dense, light, metrics, layout);
            let pid_click = plugin_id.to_owned();
            let hid_click = host.host_id.clone();
            let pk_click = path_key.clone();
            let folder_row = chrome::tree_row_shell(
                gpui::SharedString::from(format!(
                    "remote-folder:{plugin_id}:{}:{path_key}",
                    host.host_id
                )),
                shell,
                p,
            )
            .child(
                row()
                    .w(px(TreeMetrics::ARROW))
                    .flex_none()
                    .justify_center()
                    .child(p.tree_icon(if collapsed { CHEVRON } else { DOWN }, 12., p.muted)),
            )
            .child(
                node_icon(true, None, None, None, p)
                    .size(px(19.))
                    .flex_none(),
            )
            .child(
                text(name.clone(), if dense { 11. } else { 12. }, p.sub)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(show_count, |el| el.child(count_chip(count, None, p)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.remote.toggle_folder(&pid_click, &hid_click, &pk_click);
                cx.notify();
            }));
            cur = cur.child(folder_row);
            if !collapsed {
                self.push_remote_tree_rows(
                    &mut cur,
                    plugin_id,
                    host,
                    child,
                    &path_key,
                    level + 1,
                    metrics,
                    p,
                    cx,
                );
            }
        }
        for proj in &node.projects {
            cur = cur.child(self.remote_project_row(plugin_id, host, proj, level, metrics, p, cx));
        }
        *list = cur;
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_project_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        proj: &RemoteProject,
        level: usize,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let tool_id = default_tool_id(proj);
        let default_tool = proj
            .default_tool
            .as_deref()
            .map(parse_remote_tool)
            .unwrap_or_else(|| parse_remote_tool(&tool_id));
        let (active_count, unread, first_live) = active_project_stats(
            &self.tabs,
            plugin_id,
            &host.host_id,
            &proj.remote_project_id,
            proj.active_sessions.len(),
        );
        let show_count = active_count > 0 && self.prefs.appearance.counts;
        let dense = self.prefs.appearance.dense;
        let light = self.prefs.light;
        let hover_actions = self.tree_hover_enabled(cx);
        let font_size = if dense { 12. } else { 13. };
        let selected = self.page == Page::Desk
            && self
                .active()
                .and_then(|id| self.tab(id))
                .is_some_and(|tab| {
                    matches_remote_tab(tab, plugin_id, &host.host_id, &proj.remote_project_id)
                });
        let target = self
            .menu
            .as_ref()
            .and_then(|m| m.remote.as_ref())
            .is_some_and(|m| {
                matches!(
                    m,
                    RemoteMenu::Project {
                        plugin_id: mp,
                        host_id: mh,
                        remote_project_id: mr,
                    } if mp == plugin_id && mh == &host.host_id && mr == &proj.remote_project_id
                )
            });
        let highlight = selected || target;
        let layout = metrics.layout(
            level,
            false,
            false,
            if show_count { active_count } else { 0 },
        );
        let accent_bar_h = if selected { 16. } else { 12. };
        let accent_bar_top = ((metrics.height - accent_bar_h) * 0.5).max(0.).floor();
        let row_key = format!("{}:{}:{}", plugin_id, host.host_id, proj.remote_project_id);
        let tip = format!("{}    {}", proj.name, proj.display_path);

        let pid_click = plugin_id.to_owned();
        let hid_click = host.host_id.clone();
        let rpid_click = proj.remote_project_id.clone();
        let tid_click = tool_id.clone();

        let pid_start = plugin_id.to_owned();
        let hid_start = host.host_id.clone();
        let rpid_start = proj.remote_project_id.clone();
        let tid_start = tool_id;

        let pid_menu = plugin_id.to_owned();
        let hid_menu = host.host_id.clone();
        let rpid_menu = proj.remote_project_id.clone();

        let pid_more = plugin_id.to_owned();
        let hid_more = host.host_id.clone();
        let rpid_more = proj.remote_project_id.clone();

        let shell =
            chrome::RowShellSpec::new(false, false, highlight, dense, light, metrics, layout);
        chrome::tree_row_shell(
            gpui::SharedString::from(format!("remote-proj:{row_key}")),
            shell,
            p,
        )
        .when_some(proj.color, |e, accent| {
            e.child(
                div()
                    .absolute()
                    .left(px(2.))
                    .top(px(accent_bar_top))
                    .w(px(2.))
                    .h(px(accent_bar_h))
                    .rounded_full()
                    .bg(rgb(accent))
                    .opacity(if selected { 1.0 } else { 0.55 }),
            )
        })
        .child(
            node_icon(
                false,
                proj.color,
                proj.icon.as_deref(),
                Some(default_tool),
                p,
            )
            .size(px(19.))
            .flex_none(),
        )
        .child(
            row()
                .flex_1()
                .min_w_0()
                .gap(px(layout.label_gap))
                .child(
                    text(
                        proj.name.clone(),
                        font_size,
                        if selected { p.text } else { p.sub },
                    )
                    .id(gpui::SharedString::from(format!(
                        "remote-proj-label:{row_key}"
                    )))
                    .font_weight(FontWeight::MEDIUM)
                    .min_w_0()
                    .truncate()
                    .when(hover_actions, |el| el.tooltip(p.tree_tip(tip))),
                )
                .when(show_count, |el| {
                    el.child(count_chip(
                        active_count,
                        Some(if unread { p.accent } else { p.green }),
                        p,
                    ))
                }),
        )
        .child(
            chrome::quiet_status_slot(hover_actions)
                .when(unread && !show_count, |el| el.child(dot(p.accent))),
        )
        .when(hover_actions, |el| {
            let start_id = gpui::SharedString::from(format!("remote-start:{row_key}"));
            let more_id = gpui::SharedString::from(format!("remote-more:{row_key}"));
            el.child(
                chrome::quick_action_slot(metrics.end)
                    .child(
                        row()
                            .id(start_id)
                            .size(px(22.))
                            .rounded_md()
                            .justify_center()
                            .hover(move |s| s.bg(rgb(p.panel)))
                            .tooltip(p.tree_tip(self.t("新开终端", "New terminal")))
                            .child(p.tree_icon(PLAY, 14., 0x34c759))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.open_remote_terminal(
                                    pid_start.clone(),
                                    hid_start.clone(),
                                    rpid_start.clone(),
                                    TerminalOpenMode::Spawn {
                                        tool: tid_start.clone(),
                                        resume_native_id: None,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .child(
                        p.icon_button(more_id, MORE)
                            .size(px(22.))
                            .tooltip(p.tree_tip(self.t("工具与会话", "Tools & sessions")))
                            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                ui.open_remote_menu(
                                    RemoteMenu::Project {
                                        plugin_id: pid_more.clone(),
                                        host_id: hid_more.clone(),
                                        remote_project_id: rpid_more.clone(),
                                    },
                                    e.position(),
                                    cx,
                                );
                            })),
                    ),
            )
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                ui.open_remote_menu(
                    RemoteMenu::Project {
                        plugin_id: pid_menu.clone(),
                        host_id: hid_menu.clone(),
                        remote_project_id: rpid_menu.clone(),
                    },
                    e.position,
                    cx,
                );
            }),
        )
        .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
            if e.click_count() < 2
                && let Some(tab_id) = first_live
            {
                if ui.page == Page::Settings {
                    ui.leave_settings_for(None, cx);
                    if ui.page != Page::Desk {
                        return;
                    }
                }
                ui.focus_tab(tab_id, cx);
                return;
            }
            ui.open_remote_terminal(
                pid_click.clone(),
                hid_click.clone(),
                rpid_click.clone(),
                TerminalOpenMode::Spawn {
                    tool: tid_click.clone(),
                    resume_native_id: None,
                },
                cx,
            );
        }))
    }

    pub(crate) fn remote_menu(
        &self,
        menu: &RemoteMenu,
        position: Point<Pixels>,
        p: Theme,
        height: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let zh = self.lang() == crate::model::Language::Chinese;
        let menu_bg = p.menu_surface();
        let mut list = p
            .floating_menu("remote-context-menu")
            .w(px(if zh { 208. } else { 224. }))
            .max_h(px((height - 44.).max(120.)))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }));

        match menu {
            RemoteMenu::Host { plugin_id, host_id } => {
                if let Some(host) = self.remote.find_host(plugin_id, host_id) {
                    let is_online = host.state == RemoteHostState::Online;
                    let is_collapsed = self.remote.is_host_collapsed(plugin_id, host_id);
                    let can_connect = matches!(host.state, RemoteHostState::Offline);
                    if let Some(err) = &host.error {
                        list = list.child(
                            text(err.clone(), 11., p.red)
                                .px(px(8.))
                                .py(px(4.))
                                .line_height(gpui::rems(16. / 16.)),
                        );
                    }
                    let (pid, hid) = (plugin_id.clone(), host_id.clone());
                    let rename = row()
                        .id("remote-menu-rename")
                        .gap(px(8.))
                        .min_h(px(26.))
                        .py(px(4.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_color(rgb(p.sub))
                        .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
                        .child(icon(PEN, 14., p.sub).opacity(0.75))
                        .child(text(self.t("重命名", "Rename"), 12., p.text))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.rename_remote_host(pid.clone(), hid.clone(), cx);
                        }));
                    if is_online {
                        let pid = plugin_id.clone();
                        let hid = host_id.clone();
                        list = list.child(
                            row()
                                .id("remote-menu-toggle")
                                .gap(px(8.))
                                .min_h(px(26.))
                                .py(px(4.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_color(rgb(p.sub))
                                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
                                .child(
                                    icon(if is_collapsed { CHEVRON } else { DOWN }, 14., p.sub)
                                        .opacity(0.75),
                                )
                                .child(text(
                                    if is_collapsed {
                                        self.t("展开项目", "Expand projects")
                                    } else {
                                        self.t("折叠项目", "Collapse projects")
                                    },
                                    12.,
                                    p.text,
                                ))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.menu = None;
                                    ui.remote.toggle_host(&pid, &hid);
                                    cx.notify();
                                })),
                        );
                        let pid = plugin_id.clone();
                        let hid = host_id.clone();
                        list = list
                            .child(rename)
                            .child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(p.menu_separator()))
                            .child(
                                row()
                                    .id("remote-menu-disconnect")
                                    .gap(px(8.))
                                    .min_h(px(26.))
                                    .py(px(4.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .text_color(rgb(p.red))
                                    .hover(move |s| s.bg(rgb(mix(menu_bg, p.red, 10))))
                                    .child(icon(STOP, 14., p.red))
                                    .child(text(self.t("断开连接", "Disconnect"), 12., p.red))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.menu = None;
                                        ui.remote_disconnect_host(pid.clone(), hid.clone(), cx);
                                    })),
                            );
                    } else if can_connect {
                        let pid = plugin_id.clone();
                        let hid = host_id.clone();
                        list = list.child(
                            row()
                                .id("remote-menu-connect")
                                .gap(px(8.))
                                .min_h(px(26.))
                                .py(px(4.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_color(rgb(p.sub))
                                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
                                .child(icon(PLAY, 14., p.green))
                                .child(text(self.t("连接主机", "Connect host"), 12., p.text))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.menu = None;
                                    ui.remote_connect_host(pid.clone(), hid.clone(), cx);
                                })),
                        );
                        list = list.child(rename);
                    } else {
                        list = list.child(
                            text(state_label(host.state, zh), 11., state_color(host.state, p))
                                .px(px(8.))
                                .py(px(4.)),
                        );
                        list = list.child(rename);
                    }
                }
            }
            RemoteMenu::Project {
                plugin_id,
                host_id,
                remote_project_id,
            } => {
                if let (Some(host), Some(proj)) = (
                    self.remote.find_host(plugin_id, host_id),
                    self.remote
                        .find_project(plugin_id, host_id, remote_project_id),
                ) {
                    list = list.child(
                        text(self.t("启动终端", "Launch terminal"), 11., p.muted)
                            .px(px(8.))
                            .py(px(4.)),
                    );
                    let fallback = if proj.available_tools.is_empty() {
                        vec![crate::remote::RemoteTool {
                            id: default_tool_id(proj),
                            label: "Bash".into(),
                            is_cli: false,
                        }]
                    } else {
                        Vec::new()
                    };
                    let tools = proj.available_tools.iter().chain(fallback.iter());
                    for (idx, tool) in tools.enumerate() {
                        let pid = plugin_id.clone();
                        let hid = host_id.clone();
                        let rpid = remote_project_id.clone();
                        let tid = tool.id.clone();
                        let parsed = parse_remote_tool(&tool.id);
                        list = list.child(
                            row()
                                .id(("remote-menu-tool", idx))
                                .gap(px(8.))
                                .min_h(px(26.))
                                .py(px(4.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .child(crate::editor::sized_tool_icon(parsed, 14., p))
                                .child(
                                    text(tool.label.clone(), 12., p.text)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                )
                                .when(tool.is_cli, |el| {
                                    el.child(text("CLI", 10., p.accent).flex_none())
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.menu = None;
                                    ui.open_remote_terminal(
                                        pid.clone(),
                                        hid.clone(),
                                        rpid.clone(),
                                        TerminalOpenMode::Spawn {
                                            tool: tid.clone(),
                                            resume_native_id: None,
                                        },
                                        cx,
                                    );
                                })),
                        );
                    }
                    if !proj.active_sessions.is_empty() {
                        list = list
                            .child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(p.menu_separator()))
                            .child(
                                text(self.t("活跃会话", "Active sessions"), 11., p.muted)
                                    .px(px(8.))
                                    .py(px(4.)),
                            );
                        for (idx, sess) in proj.active_sessions.iter().enumerate() {
                            let pid_att = plugin_id.clone();
                            let hid_att = host_id.clone();
                            let rpid_att = remote_project_id.clone();
                            let sid_att = sess.session_id.clone();
                            let pid_kill = plugin_id.clone();
                            let hid_kill = host_id.clone();
                            let sid_kill = sess.session_id.clone();
                            let kill_label =
                                format!("{} · {} ({})", host.label, proj.name, sess.tool);
                            let role_color = match sess.role.as_str() {
                                "writer" => p.green,
                                "reader" => p.blue,
                                _ => p.muted,
                            };
                            list = list.child(
                                row()
                                    .id(("remote-menu-sess", idx))
                                    .gap(px(6.))
                                    .min_h(px(26.))
                                    .py(px(3.))
                                    .pl(px(8.))
                                    .pr(px(4.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .child(dot(role_color).size(px(6.)))
                                    .child(
                                        text(sess.tool.clone(), 12., p.text)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                    )
                                    .child(text(sess.role.clone(), 10., role_color).flex_none())
                                    .child(
                                        row()
                                            .id(("remote-menu-kill", idx))
                                            .size(px(20.))
                                            .rounded(px(4.))
                                            .justify_center()
                                            .text_color(rgb(p.red))
                                            .hover(move |s| s.bg(rgb(mix(menu_bg, p.red, 12))))
                                            .tooltip(p.tip(
                                                self.t("结束远端会话", "Terminate remote session"),
                                            ))
                                            .child(icon(CROSS, 11., p.red))
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                cx.stop_propagation();
                                                ui.menu = None;
                                                ui.ask(
                                                    Confirm::TerminateRemoteSession {
                                                        plugin_id: pid_kill.clone(),
                                                        host_id: hid_kill.clone(),
                                                        session_id: sid_kill.clone(),
                                                        label: kill_label.clone(),
                                                    },
                                                    cx,
                                                );
                                            })),
                                    )
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.menu = None;
                                        ui.open_remote_terminal(
                                            pid_att.clone(),
                                            hid_att.clone(),
                                            rpid_att.clone(),
                                            TerminalOpenMode::Attach {
                                                session_id: sid_att.clone(),
                                                last_acked_seq: 0,
                                            },
                                            cx,
                                        );
                                    })),
                            );
                        }
                    }
                }
            }
        }

        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(7.))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::RemoteTool;

    fn sample_project(tools: Vec<RemoteTool>) -> RemoteProject {
        RemoteProject {
            host_id: "h-1".into(),
            remote_project_id: "p-1".into(),
            name: "demo".into(),
            display_path: "/tmp/demo".into(),
            available_tools: tools,
            active_sessions: Vec::new(),
            group: Vec::new(),
            default_tool: None,
            icon: None,
            color: None,
        }
    }

    #[test]
    fn remote_tree_groups_nested_folders_and_preserves_order() {
        let mut p1 = sample_project(vec![]);
        p1.name = "root-proj".into();
        let mut p2 = sample_project(vec![]);
        p2.name = "sub-a".into();
        p2.group = vec!["Work".into(), "Rust".into()];
        let mut p3 = sample_project(vec![]);
        p3.name = "sub-b".into();
        p3.group = vec!["Work".into()];
        let list = [p1, p2, p3];
        let tree = build_remote_tree(&list);
        assert_eq!(tree.projects.len(), 1);
        assert_eq!(tree.subfolders.len(), 1);
        assert_eq!(tree.subfolders[0].0, "Work");
        assert_eq!(tree.subfolders[0].1.count_projects(), 2);
        assert_eq!(tree.subfolders[0].1.subfolders[0].0, "Rust");
        assert_eq!(
            tree.subfolders[0].1.subfolders[0].1.projects[0].name,
            "sub-a"
        );
    }

    #[test]
    fn default_tool_prefers_project_default_then_shell_then_first_then_bash() {
        let mut with_pref = sample_project(vec![
            RemoteTool {
                id: "cmd".into(),
                label: "CMD".into(),
                is_cli: false,
            },
            RemoteTool {
                id: "claude".into(),
                label: "Claude".into(),
                is_cli: true,
            },
        ]);
        with_pref.default_tool = Some("claude".into());
        assert_eq!(default_tool_id(&with_pref), "claude");
        let with_cli_first = sample_project(vec![
            RemoteTool {
                id: "claude".into(),
                label: "Claude".into(),
                is_cli: true,
            },
            RemoteTool {
                id: "cmd".into(),
                label: "CMD".into(),
                is_cli: false,
            },
        ]);
        assert_eq!(default_tool_id(&with_cli_first), "cmd");

        let cli_only = sample_project(vec![RemoteTool {
            id: "codex".into(),
            label: "Codex".into(),
            is_cli: true,
        }]);
        assert_eq!(default_tool_id(&cli_only), "codex");

        let empty = sample_project(vec![]);
        assert_eq!(default_tool_id(&empty), "bash");
    }
}
