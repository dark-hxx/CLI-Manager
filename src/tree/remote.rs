//! 侧栏「远程主机」分区，与「已置顶」「本机」共用 `chrome.rs`、`TreeMetrics`
//! 和原生 `floating_menu`。只读 `self.remote`，绝不触碰 `prefs.projects` 或 `local_fs.rs`。
use super::{
    remote_edit::{RemoteEdit, RemoteNode},
    remote_menu::{HostLink, RemoteMenu},
    *,
};
use crate::remote::{RemoteFolder, RemoteHost, RemoteHostState, RemoteProject, parse_remote_tool};
use gpui::{Pixels, Point, Stateful, relative};

pub(super) fn state_color(state: RemoteHostState, p: Theme) -> u32 {
    match state {
        RemoteHostState::Online => p.green,
        RemoteHostState::Connecting => 0xe7c54e,
        RemoteHostState::Offline => p.muted,
        RemoteHostState::AuthRevoked | RemoteHostState::Incompatible => p.red,
    }
}

pub(super) fn state_label<'a>(state: RemoteHostState, zh: bool) -> &'a str {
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

/// 按对方的系统显示图标，离线时变灰；还不知道系统时用通用的服务器图标。
fn host_icon(host: &RemoteHost, p: Theme) -> gpui::Svg {
    let online = host.state == RemoteHostState::Online;
    let ink = if online { p.sub } else { p.muted };
    match host.system().1 {
        Some((key, color)) => icon(key, 15., color.filter(|_| online).unwrap_or(ink)),
        None => p.status(symbols::SERVER, 15., ink),
    }
}

pub(super) fn default_tool_id(proj: &RemoteProject) -> String {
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
    icon: Option<&'a str>,
    color: Option<u32>,
}

impl<'a> RemoteFolderNode<'a> {
    fn declare(&mut self, path: &[String], folder: &'a RemoteFolder) {
        let Some((head, tail)) = path.split_first() else {
            self.icon = folder.icon.as_deref();
            self.color = folder.color;
            return;
        };
        let index = self
            .subfolders
            .iter()
            .position(|(n, _)| n == head)
            .unwrap_or_else(|| {
                self.subfolders.push((head.clone(), Self::default()));
                self.subfolders.len() - 1
            });
        self.subfolders[index].1.declare(tail, folder);
    }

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

/// `folders` 是对方声明的目录，没有项目的目录也要显示。同一目录内置顶的项目在前。
fn build_remote_tree<'a>(
    projects: &'a [RemoteProject],
    folders: &'a [RemoteFolder],
) -> RemoteFolderNode<'a> {
    let mut root = RemoteFolderNode::default();
    for f in folders.iter().filter(|f| !f.path.is_empty()) {
        root.declare(&f.path, f);
    }
    let (pinned, rest): (Vec<_>, Vec<_>) = projects.iter().partition(|p| p.pinned);
    for p in pinned.into_iter().chain(rest) {
        root.insert(&p.group, p);
    }
    root
}

pub(super) fn matches_remote_tab(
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

        // 管理入口取自提供主机的插件，宿主不认识具体插件。
        let manage = hosts
            .iter()
            .find_map(|(plugin_id, _)| self.remote_panel_entry(plugin_id));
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
        .when_some(manage, |el, entry| {
            el.child(
                p.icon_button("remote-section-manage", ADD)
                    .size(px(20.))
                    .rounded(px(6.))
                    .tooltip(p.tip(self.t("添加或管理远程主机", "Add or manage remote hosts")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.invoke_plugin(entry.clone(), cx);
                    })),
            )
        })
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
                    .is_some_and(|r| r.node == RemoteNode::Host && r.on(&plugin_id, &host.host_id))
            });
            list = if let Some(edit) = edit {
                list.child(self.remote_host_editor(edit, &host, metrics, p, cx))
            } else {
                list.child(self.remote_host_row(&plugin_id, &host, zh, narrow, metrics, p, cx))
            };
            if host.state == RemoteHostState::Online
                && !self.remote.is_host_collapsed(&plugin_id, &host.host_id)
            {
                let tree = build_remote_tree(
                    self.remote.projects_for(&plugin_id, &host.host_id),
                    self.remote.folders_for(&plugin_id, &host.host_id),
                );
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
            remote: Some(RemoteEdit {
                plugin_id,
                host_id,
                node: RemoteNode::Host,
            }),
        });
        cx.notify();
    }

    fn remote_host_editor(
        &self,
        edit: &TreeEdit,
        host: &RemoteHost,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        self.remote_line_editor(
            edit,
            host_icon(host, p).into_any_element(),
            self.t("留空恢复电脑名", "Blank restores the computer name"),
            metrics.layout(0, true, false, 0),
            metrics,
            p,
            cx,
        )
    }

    /// 远程树里的行内输入框：主机、项目、目录改名和新建目录共用。
    #[allow(clippy::too_many_arguments)]
    fn remote_line_editor(
        &self,
        edit: &TreeEdit,
        glyph: gpui::AnyElement,
        hint: &'static str,
        layout: RowLayout,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        row()
            .id("remote-row-rename")
            .flex_none()
            .h(px(metrics.height))
            .gap(px(6.))
            .ml(px(layout.margin))
            .pl(px(layout.padding))
            .pr(px(6.))
            .child(glyph)
            .child(
                self.line_field(&edit.line, hint, p, cx)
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
        let link = HostLink::of(host);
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
        let (system, _) = host.system();
        let tip = match &host.error {
            Some(err) => format!(
                "{} · {} · {} · {}\n{}",
                host.endpoint_hint,
                host.fingerprint_short,
                system,
                state_label(host.state, zh),
                err
            ),
            None => format!(
                "{} · {} · {} · {}",
                host.endpoint_hint,
                host.fingerprint_short,
                system,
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
                .child(host_icon(host, p))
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
                        .child(text(system, 10., p.muted).flex_none()),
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
                    .child({
                        let (glyph, tint, zh, en) = link.look(p);
                        row()
                            .id(act_id)
                            .size(px(22.))
                            .rounded_md()
                            .justify_center()
                            .hover(move |s| s.bg(rgb(p.panel)))
                            .tooltip(p.tree_tip(self.t(zh, en)))
                            .child(p.tree_icon(glyph, 13., tint))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.run_host_link(link, pid_conn.clone(), hid_conn.clone(), cx);
                            }))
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
            } else if link == HostLink::Connect {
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
        let edit = self.tree_edit.as_ref().and_then(|e| {
            let remote = e.remote.as_ref()?;
            remote
                .on(plugin_id, &host.host_id)
                .then_some((e, &remote.node))
        });
        let folder_hint = self.t("目录名称", "Folder name");
        if let Some((edit, RemoteNode::NewFolder(parent))) = edit
            && parent.join("/") == prefix
        {
            cur = cur.child(
                self.remote_line_editor(
                    edit,
                    node_icon(true, None, None, None, p)
                        .size(px(19.))
                        .into_any_element(),
                    folder_hint,
                    metrics.layout(level, true, false, 0),
                    metrics,
                    p,
                    cx,
                ),
            );
        }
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
            let hover_actions = self.tree_hover_enabled(cx);
            let menu = RemoteMenu::Folder {
                plugin_id: plugin_id.to_owned(),
                host_id: host.host_id.clone(),
                path_key: path_key.clone(),
            };
            let target = self
                .menu
                .as_ref()
                .is_some_and(|m| m.remote.as_ref() == Some(&menu));
            let menu_more = menu.clone();
            let row_key = format!("{plugin_id}:{}:{path_key}", host.host_id);
            let layout = metrics.layout(level, true, false, if show_count { count } else { 0 });
            let shell =
                chrome::RowShellSpec::new(true, !collapsed, target, dense, light, metrics, layout);
            let (pid_start, hid_start, pk_start) =
                (plugin_id.to_owned(), host.host_id.clone(), path_key.clone());
            let pid_click = plugin_id.to_owned();
            let hid_click = host.host_id.clone();
            let pk_click = path_key.clone();
            let folder_row = chrome::tree_row_shell(
                gpui::SharedString::from(format!("remote-folder:{row_key}")),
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
                node_icon(true, child.color, child.icon, None, p)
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
            .child(
                chrome::quiet_status_slot(hover_actions)
                    .when(show_count, |el| el.child(count_chip(count, None, p))),
            )
            .when(hover_actions, |el| {
                el.child(
                    chrome::quick_action_slot(metrics.end)
                        .child(
                            row()
                                .id(gpui::SharedString::from(format!(
                                    "remote-folder-start:{row_key}"
                                )))
                                .size(px(22.))
                                .rounded_md()
                                .justify_center()
                                .hover(move |s| s.bg(rgb(p.panel)))
                                .tooltip(p.tree_tip(self.t("启动本目录", "Start folder")))
                                .child(p.tree_icon(PLAY, 14., 0x34c759))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    cx.stop_propagation();
                                    ui.start_remote_folder(&pid_start, &hid_start, &pk_start, cx);
                                })),
                        )
                        .child(
                            p.icon_button(
                                gpui::SharedString::from(format!("remote-folder-more:{row_key}")),
                                MORE,
                            )
                            .size(px(22.))
                            .tooltip(p.tree_tip(self.t("更多操作", "More actions")))
                            .on_click(cx.listener(
                                move |ui, e: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    ui.open_remote_menu(menu_more.clone(), e.position(), cx);
                                },
                            )),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.open_remote_menu(menu.clone(), e.position, cx);
                }),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.remote.toggle_folder(&pid_click, &hid_click, &pk_click);
                cx.notify();
            }));
            cur = match edit {
                Some((edit, RemoteNode::Folder(path))) if path.join("/") == path_key => cur.child(
                    self.remote_line_editor(
                        edit,
                        node_icon(true, child.color, child.icon, None, p)
                            .size(px(19.))
                            .into_any_element(),
                        folder_hint,
                        layout,
                        metrics,
                        p,
                        cx,
                    ),
                ),
                _ => cur.child(folder_row),
            };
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
            if let Some((edit, RemoteNode::Project(id))) = edit
                && *id == proj.remote_project_id
            {
                let tool = parse_remote_tool(&default_tool_id(proj));
                cur = cur.child(
                    self.remote_line_editor(
                        edit,
                        node_icon(false, proj.color, proj.icon.as_deref(), Some(tool), p)
                            .size(px(19.))
                            .into_any_element(),
                        self.t("项目名称", "Project name"),
                        metrics.layout(level, false, false, 0),
                        metrics,
                        p,
                        cx,
                    ),
                );
                continue;
            }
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

        let pid_start = plugin_id.to_owned();
        let hid_start = host.host_id.clone();
        let rpid_start = proj.remote_project_id.clone();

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
                                ui.spawn_remote_default(
                                    &pid_start,
                                    &hid_start,
                                    &rpid_start,
                                    None,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        p.icon_button(more_id, MORE)
                            .size(px(22.))
                            .tooltip(p.tree_tip(self.t("更多操作", "More actions")))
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
                ui.focus_remote_tab(tab_id, cx);
                return;
            }
            ui.spawn_remote_default(&pid_click, &hid_click, &rpid_click, None, cx);
        }))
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
            pinned: false,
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
        let folder = |path: &[&str], color| RemoteFolder {
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            icon: None,
            color,
        };
        let folders = [
            folder(&["Work"], Some(0x112233)),
            folder(&["Work", "Empty"], None),
        ];
        let empty = build_remote_tree(&[], &folders);
        assert_eq!(empty.subfolders[0].1.color, Some(0x112233));
        assert_eq!(empty.subfolders[0].1.subfolders[0].0, "Empty");
        assert_eq!(empty.count_projects(), 0);
        let tree = build_remote_tree(&list, &[]);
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
