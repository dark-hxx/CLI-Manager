//! Independent collapsible sidebar section for `remote.workspace.v1` hosts
//! and whitelisted projects. Never touches `prefs.projects` or `local_fs.rs`.
use super::*;
use crate::{
    plugins::remote_terminal::TerminalOpenMode,
    remote::{RemoteHost, RemoteHostState, RemoteProject},
    workspace::Confirm,
};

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

impl Workspace {
    pub(super) fn remote_section(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let zh = self.lang() == crate::model::Language::Chinese;
        let narrow = width < 210.;
        let hosts = self.remote.hosts();
        let collapsed = self.remote.section_collapsed;

        let header = row()
            .id("remote-section-header")
            .h(px(28.))
            .flex_none()
            .px(px(if narrow { 6. } else { 10. }))
            .gap(px(4.))
            .cursor_pointer()
            .border_t_1()
            .border_color(rgb(mix(p.panel, p.line, 30)))
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(p.tree_icon(if collapsed { CHEVRON } else { DOWN }, 12., p.muted))
            .child(
                text(self.t("远程主机", "Remote"), 11., p.accent)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(text(hosts.len().to_string(), 10., p.muted))
            .on_click(cx.listener(|ui, _, _, cx| {
                ui.remote.section_collapsed = !ui.remote.section_collapsed;
                cx.notify();
            }));

        let mut list = col()
            .id("remote-section-list")
            .flex_none()
            .max_h(px(220.))
            .overflow_y_scroll();
        if !collapsed {
            for (plugin_id, host) in hosts {
                list = list.child(self.remote_host_row(&plugin_id, &host, zh, narrow, p, cx));
                if host.state == RemoteHostState::Online
                    && !self.remote.is_host_collapsed(&plugin_id, &host.host_id)
                {
                    for proj in self.remote.projects_for(&plugin_id, &host.host_id) {
                        list = list
                            .child(self.remote_project_row(&plugin_id, &host, proj, narrow, p, cx));
                        if !proj.available_tools.is_empty() {
                            list =
                                list.child(self.remote_project_tools_row(
                                    &plugin_id, &host, proj, narrow, p, cx,
                                ));
                        }
                        for sess in &proj.active_sessions {
                            list =
                                list.child(self.remote_session_row(
                                    &plugin_id, &host, proj, sess, narrow, p, cx,
                                ));
                        }
                    }
                }
            }
        }

        col()
            .flex_none()
            .child(header)
            .when(!collapsed, |el| el.child(list))
    }

    fn remote_host_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        zh: bool,
        narrow: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let host_id = host.host_id.clone();
        let pid_toggle = plugin_id.to_owned();
        let hid_toggle = host.host_id.clone();
        let pid_conn = plugin_id.to_owned();
        let hid_conn = host.host_id.clone();
        let is_online = host.state == RemoteHostState::Online;
        let is_collapsed = self.remote.is_host_collapsed(plugin_id, &host.host_id);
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
        let can_connect = matches!(host.state, RemoteHostState::Offline);

        row()
            .id(gpui::SharedString::from(format!("remote-host:{host_id}")))
            .h(px(28.))
            .flex_none()
            .px(px(if narrow { 6. } else { 10. }))
            .gap(px(5.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)))
            .tooltip(p.tip(tip))
            .child(
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(state_color(host.state, p))),
            )
            .when(is_online, |el| {
                el.child(p.tree_icon(if is_collapsed { CHEVRON } else { DOWN }, 10., p.muted))
            })
            .child(
                text(host.label.clone(), 12., p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(!narrow, |el| {
                el.child(text(host.os.badge(), 10., p.muted).flex_none())
            })
            .when(can_connect || is_online, |el| {
                let action_label = if is_online {
                    self.t("断开", "Off")
                } else {
                    self.t("连接", "On")
                };
                el.child(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "remote-host-act:{host_id}"
                        )))
                        .px(px(4.))
                        .rounded(px(4.))
                        .text_size(gpui::rems(10. / 16.))
                        .text_color(rgb(p.sub))
                        .bg(rgb(p.raised))
                        .hover(move |s| s.bg(rgb(p.active)))
                        .child(action_label)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            if is_online {
                                ui.remote_disconnect_host(pid_conn.clone(), hid_conn.clone(), cx);
                            } else {
                                ui.remote_connect_host(pid_conn.clone(), hid_conn.clone(), cx);
                            }
                        })),
                )
            })
            .on_click(cx.listener(move |ui, _, _, cx| {
                if is_online {
                    ui.remote.toggle_host(&pid_toggle, &hid_toggle);
                    cx.notify();
                } else if can_connect {
                    ui.remote_connect_host(pid_toggle.clone(), hid_toggle.clone(), cx);
                }
            }))
    }

    fn remote_project_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        proj: &RemoteProject,
        narrow: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let default_tool = proj
            .available_tools
            .iter()
            .find(|t| !t.is_cli)
            .or_else(|| proj.available_tools.first())
            .map(|t| t.id.clone())
            .unwrap_or_else(|| "bash".into());
        let pid_open = plugin_id.to_owned();
        let hid_open = host.host_id.clone();
        let rpid_open = proj.remote_project_id.clone();
        let active_count = proj.active_sessions.len();
        let row_key = format!("{}:{}:{}", plugin_id, host.host_id, proj.remote_project_id);
        let first_session = proj.active_sessions.first().cloned();
        let pid_kill = plugin_id.to_owned();
        let hid_kill = host.host_id.clone();
        let kill_label = format!("{} · {}", host.label, proj.name);

        row()
            .id(gpui::SharedString::from(format!("remote-proj:{row_key}")))
            .h(px(26.))
            .flex_none()
            .pl(px(if narrow { 14. } else { 22. }))
            .pr(px(if narrow { 6. } else { 10. }))
            .gap(px(5.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)))
            .tooltip(p.tip(proj.display_path.clone()))
            .child(p.tree_icon(FOLDER, 12., p.sub))
            .child(
                text(proj.name.clone(), 12., p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(active_count > 0, |el| {
                el.child(text(active_count.to_string(), 10., p.green).flex_none())
            })
            .when_some(first_session, |el, sess| {
                el.child(
                    div()
                        .id(gpui::SharedString::from(format!("remote-kill:{row_key}")))
                        .px(px(3.))
                        .rounded(px(4.))
                        .text_size(gpui::rems(10. / 16.))
                        .text_color(rgb(p.red))
                        .hover(move |s| s.bg(rgb(p.active)))
                        .tooltip(p.tip(self.t("结束远端会话", "Terminate remote session")))
                        .child("×")
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.ask(
                                Confirm::TerminateRemoteSession {
                                    plugin_id: pid_kill.clone(),
                                    host_id: hid_kill.clone(),
                                    session_id: sess.session_id.clone(),
                                    label: kill_label.clone(),
                                },
                                cx,
                            );
                        })),
                )
            })
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.open_remote_terminal(
                    pid_open.clone(),
                    hid_open.clone(),
                    rpid_open.clone(),
                    TerminalOpenMode::Spawn {
                        tool: default_tool.clone(),
                        resume_native_id: None,
                    },
                    cx,
                );
            }))
    }

    fn remote_project_tools_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        proj: &RemoteProject,
        narrow: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        row()
            .flex_none()
            .flex_wrap()
            .pl(px(if narrow { 18. } else { 32. }))
            .pr(px(6.))
            .pb(px(3.))
            .gap(px(4.))
            .children(proj.available_tools.iter().map(|tool| {
                let pid = plugin_id.to_owned();
                let hid = host.host_id.clone();
                let rpid = proj.remote_project_id.clone();
                let tid = tool.id.clone();
                let chip_id = format!(
                    "{}:{}:{}:{}",
                    plugin_id, host.host_id, proj.remote_project_id, tool.id
                );
                let fg = if tool.is_cli { p.accent } else { p.sub };
                div()
                    .id(gpui::SharedString::from(format!("remote-tool:{chip_id}")))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(rgb(p.raised))
                    .text_size(gpui::rems(10. / 16.))
                    .text_color(rgb(fg))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(p.active)))
                    .tooltip(p.tip(tool.label.clone()))
                    .child(tool.label.clone())
                    .on_click(cx.listener(move |ui, _, _, cx| {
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
                    }))
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_session_row(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        proj: &RemoteProject,
        sess: &crate::remote::RemoteSessionSummary,
        narrow: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let pid_att = plugin_id.to_owned();
        let hid_att = host.host_id.clone();
        let rpid_att = proj.remote_project_id.clone();
        let sid_att = sess.session_id.clone();
        let pid_kill = plugin_id.to_owned();
        let hid_kill = host.host_id.clone();
        let sid_kill = sess.session_id.clone();
        let kill_label = format!("{} · {} ({})", host.label, proj.name, sess.tool);
        let skey = format!("{}:{}:{}", plugin_id, host.host_id, sess.session_id);
        let role_color = match sess.role.as_str() {
            "writer" => p.green,
            "reader" => p.blue,
            _ => p.muted,
        };
        row()
            .id(gpui::SharedString::from(format!("remote-sess:{skey}")))
            .h(px(22.))
            .flex_none()
            .pl(px(if narrow { 18. } else { 32. }))
            .pr(px(if narrow { 6. } else { 10. }))
            .gap(px(5.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)))
            .tooltip(p.tip(format!("{} · {}", sess.session_id, sess.role)))
            .child(
                div()
                    .size(px(5.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(role_color)),
            )
            .child(
                text(sess.tool.clone(), 11., p.sub)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(!narrow, |el| {
                el.child(text(sess.role.clone(), 10., role_color).flex_none())
            })
            .child(
                div()
                    .id(gpui::SharedString::from(format!("remote-sess-kill:{skey}")))
                    .px(px(3.))
                    .rounded(px(4.))
                    .text_size(gpui::rems(10. / 16.))
                    .text_color(rgb(p.red))
                    .hover(move |s| s.bg(rgb(p.active)))
                    .tooltip(p.tip(self.t("结束远端会话", "Terminate remote session")))
                    .child("×")
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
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
            }))
    }
}
