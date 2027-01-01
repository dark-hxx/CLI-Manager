//! 远程主机、目录和项目的右键菜单，以及菜单和行内按钮共用的动作。
//! 只放远端协议真正支持的操作：对方没有声明的能力不显示入口。
use super::{
    remote::{default_tool_id, matches_remote_tab, state_color, state_label},
    remote_edit::folder_paths,
    *,
};
use crate::{
    model::Panel,
    plugins::remote_terminal::TerminalOpenMode,
    remote::{
        RemoteFolder, RemoteHost, RemoteHostState, RemoteProject, parse_remote_tool, place::Place,
    },
    workspace::Confirm,
};
use gpui::{ElementId, Pixels, Point, Stateful, anchored, deferred};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteMenu {
    Host {
        plugin_id: String,
        host_id: String,
    },
    Folder {
        plugin_id: String,
        host_id: String,
        /// 目录名用 `/` 连接，与 `RemoteRegistry` 的折叠记录一致。
        path_key: String,
    },
    Project {
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
    },
}

/// 主机当前能做的连接操作。行内按钮和菜单共用，避免两处判断不一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HostLink {
    Connect,
    Reconnect,
    /// 正在连接，或断线后插件仍在自动重试：此时再发连接请求不会有任何反应。
    Cancel,
    Disconnect,
}

impl HostLink {
    pub(super) fn of(host: &RemoteHost) -> Self {
        match host.state {
            RemoteHostState::Online => Self::Disconnect,
            RemoteHostState::Connecting => Self::Cancel,
            RemoteHostState::Offline if host.error.is_some() => Self::Cancel,
            RemoteHostState::Offline => Self::Connect,
            RemoteHostState::AuthRevoked | RemoteHostState::Incompatible => Self::Reconnect,
        }
    }

    /// 图标、颜色、中英文案。
    pub(super) fn look(self, p: Theme) -> (&'static str, u32, &'static str, &'static str) {
        match self {
            Self::Connect => (PLAY, p.green, "连接主机", "Connect host"),
            Self::Reconnect => (REFRESH, p.green, "重新连接", "Reconnect"),
            Self::Cancel => (CROSS, p.red, "取消连接", "Cancel connecting"),
            Self::Disconnect => (STOP, p.red, "断开连接", "Disconnect"),
        }
    }
}

/// 项目是否在该目录或其子目录下。
pub(super) fn in_folder(proj: &RemoteProject, path_key: &str) -> bool {
    let path = proj.group.join("/");
    path.strip_prefix(path_key)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// 主机下全部目录的折叠记录名，含空目录和只有子目录的中间层。
fn folder_keys(projects: &[RemoteProject], folders: &[RemoteFolder]) -> Vec<String> {
    folder_paths(projects, folders)
        .iter()
        .map(|path| path.join("/"))
        .collect()
}

pub(super) fn menu_row(id: impl Into<ElementId>, danger: bool, p: Theme) -> Stateful<Div> {
    let hover = if danger {
        mix(p.menu_surface(), p.red, 10)
    } else {
        p.hover
    };
    row()
        .id(id)
        .flex_none()
        .gap(px(8.))
        .min_h(px(26.))
        .py(px(4.))
        .px(px(8.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover)))
}

pub(super) fn separator(p: Theme) -> Div {
    div()
        .flex_none()
        .h(px(1.))
        .mx(px(6.))
        .my(px(3.))
        .bg(p.menu_separator())
}

fn caption(label: &str, p: Theme) -> Div {
    text(label, 11., p.muted).flex_none().px(px(8.)).py(px(4.))
}

impl Workspace {
    /// 菜单项：先收起菜单再执行，动作里可以放心打开新的弹层。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn remote_item(
        &self,
        id: &'static str,
        glyph: &'static str,
        tint: Option<u32>,
        label: impl Into<String>,
        p: Theme,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let danger = tint == Some(p.red);
        menu_row(id, danger, p)
            .child(
                icon(glyph, 14., tint.unwrap_or(p.sub)).opacity(if tint.is_some() {
                    1.
                } else {
                    0.75
                }),
            )
            .child(text(label, 12., if danger { p.red } else { p.text }))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.menu = None;
                run(ui, cx);
                cx.notify();
            }))
    }

    /// 菜单目标名下已打开的终端标签。
    fn remote_tabs(&self, menu: &RemoteMenu) -> Vec<u64> {
        self.tabs
            .iter()
            .filter(|tab| match menu {
                RemoteMenu::Host { plugin_id, host_id } => tab
                    .remote
                    .as_ref()
                    .is_some_and(|m| m.plugin_id == *plugin_id && m.host_id == *host_id),
                RemoteMenu::Folder {
                    plugin_id,
                    host_id,
                    path_key,
                } => tab.remote.as_ref().is_some_and(|m| {
                    m.plugin_id == *plugin_id
                        && m.host_id == *host_id
                        && self
                            .remote
                            .find_project(plugin_id, host_id, &m.remote_project_id)
                            .is_some_and(|proj| in_folder(proj, path_key))
                }),
                RemoteMenu::Project {
                    plugin_id,
                    host_id,
                    remote_project_id,
                } => matches_remote_tab(tab, plugin_id, host_id, remote_project_id),
            })
            .map(|tab| tab.id)
            .collect()
    }

    /// 只断开本机标签，远端会话继续运行，之后可从「活跃会话」接回。
    fn remote_close_item(&self, menu: &RemoteMenu, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let count = self.remote_tabs(menu).len();
        if count == 0 {
            return None;
        }
        let target = menu.clone();
        Some(
            col().flex_none().child(separator(p)).child(
                self.remote_item(
                    "remote-menu-close-tabs",
                    CROSS,
                    None,
                    format!("{} ({count})", self.t("关闭标签", "Close tabs")),
                    p,
                    cx,
                    move |ui, cx| {
                        let ids = ui.remote_tabs(&target);
                        if let Some(&anchor) = ids.first() {
                            ui.request_tab_close(anchor, ids, cx);
                        }
                    },
                )
                .tooltip(p.tip(self.t(
                    "仅断开本机标签，远端会话保留",
                    "Detaches local tabs. Remote sessions keep running.",
                ))),
            ),
        )
    }

    pub(super) fn run_host_link(
        &mut self,
        link: HostLink,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        match link {
            HostLink::Connect | HostLink::Reconnect => {
                self.remote_connect_host(plugin_id, host_id, cx)
            }
            HostLink::Cancel | HostLink::Disconnect => {
                self.remote_disconnect_host(plugin_id, host_id, cx)
            }
        }
    }

    /// 提供远程主机的插件自己声明的侧栏入口，也就是配对和管理主机的面板。
    pub(super) fn remote_panel_entry(&self, plugin_id: &str) -> Option<crate::plugins::Shortcut> {
        self.plugins
            .commands_at("sidebar", self.lang())
            .into_iter()
            .find(|s| s.plugin == plugin_id)
    }

    /// 切到已打开的远程终端；在设置页时先离开，被拦下则不切换。
    pub(super) fn focus_remote_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if self.page == Page::Settings {
            self.leave_settings_for(None, cx);
            if self.page != Page::Desk {
                return;
            }
        }
        self.focus_tab(tab_id, cx);
    }

    /// 用默认工具新开会话；`split` 为 `Some(true)` 时向下分屏，`Some(false)` 向右。
    pub(super) fn spawn_remote_default(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        remote_project_id: &str,
        split: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(tool) = self
            .remote
            .find_project(plugin_id, host_id, remote_project_id)
            .map(default_tool_id)
        else {
            return;
        };
        if split.is_some() && self.layout_locked(cx) {
            return;
        }
        let split = split.and_then(|vertical| {
            self.current()
                .and_then(|g| g.focus)
                .map(|anchor| (anchor, vertical))
        });
        self.open_remote_terminal_at(
            plugin_id.to_owned(),
            host_id.to_owned(),
            remote_project_id.to_owned(),
            TerminalOpenMode::Spawn {
                tool,
                resume_native_id: None,
            },
            split,
            cx,
        );
    }

    pub(super) fn start_remote_folder(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        path_key: &str,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = self
            .remote
            .projects_for(plugin_id, host_id)
            .iter()
            .filter(|proj| in_folder(proj, path_key))
            .map(|proj| proj.remote_project_id.clone())
            .collect();
        if ids.len() + self.tabs.len() > 32 {
            self.show(
                self.t(
                    "会话总数将超过 32，未启动",
                    "32-tab limit exceeded. None started.",
                ),
                cx,
            );
            return;
        }
        for id in ids {
            self.spawn_remote_default(plugin_id, host_id, &id, None, cx);
        }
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
        let list = p
            .floating_menu("remote-context-menu")
            .w(px(if zh { 208. } else { 224. }))
            .max_h(px((height - 44.).max(120.)))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }));
        let list = match menu {
            RemoteMenu::Host { plugin_id, host_id } => {
                self.remote_host_items(list, menu, plugin_id, host_id, p, cx)
            }
            RemoteMenu::Folder {
                plugin_id,
                host_id,
                path_key,
            } => self.remote_folder_items(list, menu, plugin_id, host_id, path_key, p, cx),
            RemoteMenu::Project {
                plugin_id,
                host_id,
                remote_project_id,
            } => {
                self.remote_project_items(list, menu, plugin_id, host_id, remote_project_id, p, cx)
            }
        };

        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(7.))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn remote_host_items(
        &self,
        mut list: Stateful<Div>,
        menu: &RemoteMenu,
        plugin_id: &str,
        host_id: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(host) = self.remote.find_host(plugin_id, host_id) else {
            return list;
        };
        let zh = self.lang() == crate::model::Language::Chinese;
        let ids = || (plugin_id.to_owned(), host_id.to_owned());
        if host.state != RemoteHostState::Online {
            list = list.child(
                text(state_label(host.state, zh), 11., state_color(host.state, p))
                    .flex_none()
                    .px(px(8.))
                    .py(px(4.)),
            );
        }
        if let Some(err) = &host.error {
            list = list.child(
                text(err.clone(), 11., p.red)
                    .px(px(8.))
                    .py(px(4.))
                    .line_height(gpui::rems(1.)),
            );
        }
        if host.state == RemoteHostState::Online {
            let collapsed = self.remote.is_host_collapsed(plugin_id, host_id);
            let (pid, hid) = ids();
            list = list.child(
                self.remote_item(
                    "remote-menu-toggle",
                    if collapsed { CHEVRON } else { DOWN },
                    None,
                    if collapsed {
                        self.t("展开项目", "Expand projects")
                    } else {
                        self.t("折叠项目", "Collapse projects")
                    }
                    .to_owned(),
                    p,
                    cx,
                    move |ui, _| ui.remote.toggle_host(&pid, &hid),
                ),
            );
            let folders = folder_keys(
                self.remote.projects_for(plugin_id, host_id),
                self.remote.folders_for(plugin_id, host_id),
            );
            if !collapsed && !folders.is_empty() {
                // 只要还有展开的目录就先全部折叠，否则全部展开。
                let fold = folders
                    .iter()
                    .any(|key| !self.remote.is_folder_collapsed(plugin_id, host_id, key));
                let (pid, hid) = ids();
                list = list.child(
                    self.remote_item(
                        "remote-menu-folders",
                        LAYERS,
                        None,
                        if fold {
                            self.t("折叠全部目录", "Collapse all folders")
                        } else {
                            self.t("展开全部目录", "Expand all folders")
                        }
                        .to_owned(),
                        p,
                        cx,
                        move |ui, _| {
                            for key in &folders {
                                if ui.remote.is_folder_collapsed(&pid, &hid, key) != fold {
                                    ui.remote.toggle_folder(&pid, &hid, key);
                                }
                            }
                        },
                    ),
                );
            }
        }
        list = self.remote_create_items(list, plugin_id, host, "", p, cx);
        let (pid, hid) = ids();
        list = list.child(self.remote_item(
            "remote-menu-rename",
            PEN,
            None,
            self.t("重命名", "Rename").to_owned(),
            p,
            cx,
            move |ui, cx| ui.rename_remote_host(pid.clone(), hid.clone(), cx),
        ));
        for (id, zh, en, value) in [
            (
                "remote-menu-copy-address",
                "复制地址",
                "Copy address",
                &host.endpoint_hint,
            ),
            (
                "remote-menu-copy-fingerprint",
                "复制指纹",
                "Copy fingerprint",
                &host.fingerprint_short,
            ),
        ] {
            if !value.is_empty() {
                list = list.child(self.remote_copy_item(id, self.t(zh, en), value, p, cx));
            }
        }
        if let Some(entry) = self.remote_panel_entry(plugin_id) {
            list = list.child(self.remote_item(
                "remote-menu-panel",
                GLOBE,
                None,
                self.t("管理远程主机", "Manage remote hosts").to_owned(),
                p,
                cx,
                move |ui, cx| ui.invoke_plugin(entry.clone(), cx),
            ));
        }
        let link = HostLink::of(host);
        let (glyph, tint, zh, en) = link.look(p);
        let (pid, hid) = ids();
        list.children(self.remote_close_item(menu, p, cx))
            .child(separator(p))
            .child(self.remote_item(
                "remote-menu-link",
                glyph,
                Some(tint),
                self.t(zh, en).to_owned(),
                p,
                cx,
                move |ui, cx| ui.run_host_link(link, pid.clone(), hid.clone(), cx),
            ))
    }

    fn remote_copy_item(
        &self,
        id: &'static str,
        label: &str,
        value: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let copied = value.to_owned();
        let tip = copied.clone();
        self.remote_item(id, COPY, None, label.to_owned(), p, cx, move |ui, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            ui.show(ui.t("已复制", "Copied"), cx);
        })
        .tooltip(p.tip(tip))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_folder_items(
        &self,
        list: Stateful<Div>,
        menu: &RemoteMenu,
        plugin_id: &str,
        host_id: &str,
        path_key: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let ids = || {
            (
                plugin_id.to_owned(),
                host_id.to_owned(),
                path_key.to_owned(),
            )
        };
        let collapsed = self
            .remote
            .is_folder_collapsed(plugin_id, host_id, path_key);
        let (pid, hid, key) = ids();
        let start = self.remote_item(
            "remote-menu-start-folder",
            PLAY,
            None,
            self.t("启动本目录", "Start folder").to_owned(),
            p,
            cx,
            move |ui, cx| ui.start_remote_folder(&pid, &hid, &key, cx),
        );
        let (pid, hid, key) = ids();
        let toggle = self.remote_item(
            "remote-menu-toggle-folder",
            if collapsed { CHEVRON } else { DOWN },
            None,
            if collapsed {
                self.t("展开目录", "Expand folder")
            } else {
                self.t("折叠目录", "Collapse folder")
            }
            .to_owned(),
            p,
            cx,
            move |ui, _| ui.remote.toggle_folder(&pid, &hid, &key),
        );
        let list = list.child(start).child(toggle);
        let list = match self.remote.find_host(plugin_id, host_id) {
            Some(host) => self.remote_folder_edits(list, plugin_id, host, path_key, p, cx),
            None => list,
        };
        list.children(self.remote_close_item(menu, p, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_project_items(
        &self,
        mut list: Stateful<Div>,
        menu: &RemoteMenu,
        plugin_id: &str,
        host_id: &str,
        remote_project_id: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (Some(host), Some(proj)) = (
            self.remote.find_host(plugin_id, host_id),
            self.remote
                .find_project(plugin_id, host_id, remote_project_id),
        ) else {
            return list;
        };
        let ids = || {
            (
                plugin_id.to_owned(),
                host_id.to_owned(),
                remote_project_id.to_owned(),
            )
        };
        let (pid, hid, rpid) = ids();
        list = list.child(self.remote_item(
            "remote-menu-open",
            PLAY,
            None,
            self.t("打开终端", "Open terminal").to_owned(),
            p,
            cx,
            move |ui, cx| {
                let live = ui
                    .tabs
                    .iter()
                    .find(|t| t.live() && matches_remote_tab(t, &pid, &hid, &rpid))
                    .map(|t| t.id);
                match live {
                    Some(id) => ui.focus_remote_tab(id, cx),
                    None => ui.spawn_remote_default(&pid, &hid, &rpid, None, cx),
                }
            },
        ));
        for (id, glyph, label, split) in [
            (
                "remote-menu-new",
                TERMINAL,
                self.t("新开会话", "New session"),
                None,
            ),
            (
                "remote-menu-right",
                SPLIT,
                self.t("向右分屏", "Split right"),
                Some(false),
            ),
            (
                "remote-menu-down",
                SPLIT_DOWN,
                self.t("向下分屏", "Split down"),
                Some(true),
            ),
        ] {
            let (pid, hid, rpid) = ids();
            list = list.child(self.remote_item(
                id,
                glyph,
                None,
                label.to_owned(),
                p,
                cx,
                move |ui, cx| ui.spawn_remote_default(&pid, &hid, &rpid, split, cx),
            ));
        }
        for (id, glyph, label, feature, panel) in [
            (
                "remote-menu-files",
                FOLDER,
                self.t("浏览文件", "Browse files"),
                "files.v1",
                Panel::Files,
            ),
            (
                "remote-menu-git",
                BRANCH,
                self.t("Git 变更", "Git changes"),
                "git.v1",
                Panel::Git,
            ),
        ] {
            if !host.supports(feature) {
                continue;
            }
            let place = Place {
                plugin_id: plugin_id.to_owned(),
                host_id: host_id.to_owned(),
                project_id: remote_project_id.to_owned(),
                rel: String::new(),
            };
            list = list.child(self.remote_item(
                id,
                glyph,
                None,
                label.to_owned(),
                p,
                cx,
                move |ui, cx| ui.open_remote_panel(place.clone(), panel, cx),
            ));
        }
        if !proj.display_path.is_empty() {
            list = list.child(self.remote_copy_item(
                "remote-menu-copy-path",
                self.t("复制远端路径", "Copy remote path"),
                &proj.display_path,
                p,
                cx,
            ));
        }
        list = self.remote_project_edits(list, plugin_id, host, proj, p, cx);
        if !proj.available_tools.is_empty() {
            list = list
                .child(separator(p))
                .child(caption(self.t("选择工具启动", "Launch with"), p));
        }
        for (idx, tool) in proj.available_tools.iter().enumerate() {
            let (pid, hid, rpid) = ids();
            let tid = tool.id.clone();
            list = list.child(
                menu_row(("remote-menu-tool", idx), false, p)
                    .child(crate::editor::sized_tool_icon(
                        parse_remote_tool(&tool.id),
                        14.,
                        p,
                    ))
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
                        cx.notify();
                    })),
            );
        }
        if !proj.active_sessions.is_empty() {
            list = list
                .child(separator(p))
                .child(caption(self.t("活跃会话", "Active sessions"), p));
        }
        for (idx, sess) in proj.active_sessions.iter().enumerate() {
            let (pid, hid, rpid) = ids();
            let sid = sess.session_id.clone();
            let (pid_kill, hid_kill, _) = ids();
            let sid_kill = sess.session_id.clone();
            let kill_label = format!("{} · {} ({})", host.label, proj.name, sess.tool);
            let role_color = match sess.role.as_str() {
                "writer" => p.green,
                "reader" => p.blue,
                _ => p.muted,
            };
            let kill_hover = mix(p.menu_surface(), p.red, 12);
            list = list.child(
                menu_row(("remote-menu-sess", idx), false, p)
                    .gap(px(6.))
                    .pr(px(4.))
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
                            .hover(move |s| s.bg(rgb(kill_hover)))
                            .tooltip(p.tip(self.t("结束远端会话", "Terminate remote session")))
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
                            pid.clone(),
                            hid.clone(),
                            rpid.clone(),
                            TerminalOpenMode::Attach {
                                session_id: sid.clone(),
                                last_acked_seq: 0,
                            },
                            cx,
                        );
                        cx.notify();
                    })),
            );
        }
        list.children(self.remote_close_item(menu, p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::RemoteOs;

    fn host(state: RemoteHostState, error: Option<&str>) -> RemoteHost {
        RemoteHost {
            host_id: "h-1".into(),
            label: "demo".into(),
            endpoint_hint: "10.0.0.2:7443".into(),
            state,
            os: RemoteOs::Windows,
            distro: None,
            arch: "x86_64".into(),
            fingerprint_short: "ab:cd".into(),
            error: error.map(str::to_owned),
            features: Vec::new(),
            read_only: false,
        }
    }

    fn project(id: &str, group: &[&str]) -> RemoteProject {
        RemoteProject {
            host_id: "h-1".into(),
            remote_project_id: id.into(),
            name: id.into(),
            display_path: "/tmp/demo".into(),
            available_tools: Vec::new(),
            active_sessions: Vec::new(),
            group: group.iter().map(|s| (*s).to_owned()).collect(),
            default_tool: None,
            icon: None,
            color: None,
            pinned: false,
        }
    }

    #[test]
    fn a_retrying_or_connecting_host_offers_cancel_instead_of_a_dead_connect() {
        use RemoteHostState::*;
        for (state, error, expected) in [
            (Online, None, HostLink::Disconnect),
            (Connecting, None, HostLink::Cancel),
            (Offline, Some("timed out"), HostLink::Cancel),
            (Offline, None, HostLink::Connect),
            (AuthRevoked, Some("revoked"), HostLink::Reconnect),
            (Incompatible, None, HostLink::Reconnect),
        ] {
            assert_eq!(HostLink::of(&host(state, error)), expected, "{state:?}");
        }
    }

    #[test]
    fn folder_scope_covers_subfolders_but_not_name_prefixes() {
        let nested = project("a", &["Work", "Rust"]);
        assert!(in_folder(&nested, "Work"));
        assert!(in_folder(&nested, "Work/Rust"));
        assert!(!in_folder(&nested, "Wor"));
        assert!(!in_folder(&project("b", &["Workshop"]), "Work"));
        assert!(!in_folder(&project("c", &[]), "Work"));
    }

    #[test]
    fn folder_keys_include_intermediate_levels_once() {
        let list = [
            project("a", &["Work", "Rust"]),
            project("b", &["Work"]),
            project("c", &[]),
        ];
        let empty = RemoteFolder {
            path: vec!["Empty".into()],
            icon: None,
            color: None,
        };
        assert_eq!(folder_keys(&list, &[empty]), ["Empty", "Work", "Work/Rust"]);
    }
}
