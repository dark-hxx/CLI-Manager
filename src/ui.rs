use gpui::{Div, FontWeight, MouseButton, Render, Stateful, Window, div, prelude::*, px, rgb};

use crate::{
    model::Tool,
    style::*,
    workspace::{Confirm, Page, Process, Tab, Workspace},
};

impl Workspace {
    fn header(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        let project = self.project();
        let desk = self.page == Page::Desk;
        let title = match self.page {
            Page::Desk => project
                .map(|p| p.name.clone())
                .unwrap_or_else(|| self.t("工作台", "Workspace").into()),
            Page::Settings => self.t("设置", "Settings").into(),
            Page::History => {
                let title = self.t("启动记录", "Recent launches");
                self.history_filter
                    .and_then(|id| self.prefs.project(id))
                    .map_or_else(
                        || title.into(),
                        |item| format!("{title}   /   {}", item.name),
                    )
            }
        };
        row()
            .flex_none()
            .h(px(49.))
            .px(px(16.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(p.line))
            .when(hidden, |el| {
                el.child(
                    p.icon_button("rail", PANEL)
                        .tooltip(
                            p.tip(self.shortcut_tip("b", self.t("切换侧栏", "Toggle sidebar"))),
                        )
                        .on_click(cx.listener(|ui, _, window, cx| {
                            ui.toggle_sidebar(window.viewport_size().width.into(), cx);
                        })),
                )
            })
            .child(
                text(title, 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .flex_1()
                    .min_w_0(),
            )
            .when(!desk, |el| {
                el.child(
                    p.button("desk", self.t("返回工作台", "Back to workspace"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Desk, cx))),
                )
            })
    }

    fn welcome(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let key = self.shortcut_label("t");
        let no_project = self.prefs.last.is_none();
        let hint = if no_project {
            self.t(
                "先为终端选择工作目录和 Shell。",
                "Choose a working folder and shell first.",
            )
            .to_owned()
        } else if hidden {
            if key.is_empty() {
                self.t(
                    "在当前项目打开默认 Shell。",
                    "Open the default shell for this project.",
                )
                .to_owned()
            } else {
                format!("{key} · {}", self.t("新建终端", "New terminal"))
            }
        } else if key.is_empty() {
            self.t(
                "从左侧项目列表双击启动",
                "Double-click a project on the left to start.",
            )
            .to_owned()
        } else if self.lang() == crate::model::Language::Chinese {
            format!("{key} 新建终端，或从左侧项目列表双击启动")
        } else {
            format!("Press {key} to create a terminal, or double-click a project on the left.")
        };
        let glyph = row()
            .size(px(32.))
            .justify_center()
            .rounded(px(8.))
            .border_2()
            .border_color(rgb(0x535459))
            .bg(sheen(0x45464b, 0x1c1c20))
            .child(bold_icon("M5 5l9 7-9 7", 20., 0x40df62))
            .child(
                div()
                    .w(px(10.))
                    .h(px(3.))
                    .ml(px(-7.))
                    .mt(px(10.))
                    .rounded_full()
                    .bg(rgb(0xf3f5f7)),
            );
        let plate = row()
            .size(px(78.))
            .rounded(px(22.))
            .justify_center()
            .shadow_lg()
            .border_1()
            .border_color(gpui::rgba(0xffffff12))
            .bg(sheen(0x1b1e22, 0x131519))
            .when(self.prefs.appearance.general.classic, |el| {
                el.child(icon(TERMINAL, 32., 0xd1d5db))
            })
            .when(!self.prefs.appearance.general.classic, |el| el.child(glyph));
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .px(px(20.))
            .gap(px(9.))
            .bg(rgb(palette.background))
            .rounded_tl(px(9.))
            .child(plate)
            .child(
                text(
                    self.t("无活跃终端", "No active terminal"),
                    15.,
                    palette.foreground,
                )
                .mt(px(3.))
                .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(hint, 13., palette.foreground)
                    .opacity(0.78)
                    .text_center()
                    .max_w(px(265.))
                    .line_height(gpui::rems(20. / 16.)),
            )
            .child(
                p.primary("open-terminal")
                    .h(px(29.))
                    .mt(px(7.))
                    .px(px(11.))
                    .rounded(px(10.))
                    .text_size(gpui::rems(12. / 16.))
                    .child(if no_project {
                        self.t("新建终端", "New terminal")
                    } else {
                        self.t("打开终端", "Open terminal")
                    })
                    .on_click(cx.listener(|ui, _, _, cx| ui.new_shell(cx))),
            )
    }

    fn tabs_bar(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        if let Some(find) = &self.find {
            return self.find_bar(find, p, cx);
        }
        let split = self.current().is_some_and(|l| l.right.is_some());
        let tabs = self.tabs.iter().map(|tab| {
            let project_id = tab.project;
            let label = self
                .prefs
                .project(project_id)
                .map(|it| it.name.clone())
                .unwrap_or_default();
            let id = tab.id;
            let active = self.current().and_then(|l| l.focus) == Some(id);
            let hue = if !tab.live() {
                match &tab.process {
                    Process::Open(session) if session.code() == Some(0) => p.muted,
                    _ => p.red,
                }
            } else if active || tab.unread {
                p.accent
            } else {
                p.muted
            };
            row()
                .id(("tab", id))
                .when(self.prefs.appearance.terminal.tab_hover, |el| {
                    let directory = self
                        .prefs
                        .project(project_id)
                        .map(|project| project.path.display().to_string())
                        .unwrap_or_default();
                    let provider = tab
                        .provider
                        .as_ref()
                        .map(|v| format!(" · {v}"))
                        .unwrap_or_default();
                    el.tooltip(p.tip(format!(
                        "{label} · {}{provider}\n{directory}",
                        self.prefs.tool_label(tab.tool)
                    )))
                })
                .flex_none()
                .h(px(30.))
                .rounded_lg()
                .gap(px(7.))
                .px(px(10.))
                .cursor_pointer()
                .border_1()
                .border_color(rgb(if active { p.muted } else { p.line }))
                .bg(rgb(if self.prefs.light {
                    if active { p.panel } else { p.bg }
                } else if active {
                    0x20232a
                } else {
                    0x282b32
                }))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(dot(hue))
                .child(crate::editor::tool_icon(tab.tool, p))
                .child(
                    text(label, 13., if active { p.text } else { p.sub })
                        .max_w(px(135.))
                        .truncate(),
                )
                .child(
                    text(
                        format!(
                            "{} · {}",
                            tab.ssh
                                .as_ref()
                                .map_or(self.prefs.tool_label(tab.tool), |h| h.name.as_str()),
                            id
                        ),
                        11.,
                        p.muted,
                    )
                    .max_w(px(120.))
                    .truncate(),
                )
                .when(tab.resumed, |el| {
                    el.child(p.badge(self.t("续聊", "Resume")))
                })
                .when_some(tab.provider.as_ref(), |el, name| {
                    el.child(
                        text(name, 12., p.accent)
                            .id(("tab-provider", id))
                            .max_w(px(112.))
                            .truncate()
                            .tooltip(p.tip(format!(
                                "{}: {name}",
                                self.t("启动时供应商", "Provider at launch")
                            ))),
                    )
                })
                .child(
                    p.icon_button(("close", id), CROSS)
                        .size(px(21.))
                        .tooltip(p.tip(self.t("关闭会话", "Close session")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.request_close(id, cx);
                        })),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |ui, _, _, cx| ui.request_close(id, cx)),
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if ui.project_id() != Some(project_id) {
                        ui.choose(project_id, cx);
                    }
                    ui.focus_tab(id, cx);
                }))
        });
        row()
            .flex_none()
            .h(px(49.))
            .px(px(7.))
            .bg(rgb(if self.prefs.light { p.rail } else { 0x30333a }))
            .gap(px(3.))
            .when(hidden, |el| {
                el.child(
                    p.icon_button("rail", PANEL)
                        .tooltip(
                            p.tip(self.shortcut_tip("b", self.t("切换侧栏", "Toggle sidebar"))),
                        )
                        .on_click(cx.listener(|ui, _, window, cx| {
                            ui.toggle_sidebar(window.viewport_size().width.into(), cx);
                        })),
                )
            })
            .child(
                row()
                    .id("tabs")
                    .gap(px(5.))
                    .track_scroll(&self.tab_scroll)
                    .overflow_x_scroll()
                    .min_w_0()
                    .h_full()
                    .children(tabs),
            )
            .child(
                p.icon_button("new", ADD)
                    .tooltip(p.tip(self.shortcut_tip("t", self.t("新建终端", "New terminal"))))
                    .on_click(cx.listener(|ui, _, _, cx| ui.new_shell(cx))),
            )
            .child(
                p.icon_button("session-picker", DOWN)
                    .w(px(20.))
                    .when(self.menu.is_none(), |el| {
                        el.tooltip(p.tip(self.t("选择 Shell 或 CLI", "Choose Shell or CLI")))
                    })
                    .on_click(cx.listener(|ui, e: &gpui::ClickEvent, _, cx| {
                        let mut pt = e.position();
                        pt.y = px(76.);
                        ui.launch_menu(pt, cx);
                    })),
            )
            .child(div().flex_1())
            .when(self.current().is_some_and(|l| l.focus.is_some()), |el| {
                el.child(self.agent_toggle(p, cx))
                    .child(
                        p.icon_button("split", if split { GRID } else { SPLIT })
                            .tooltip(p.tip(self.shortcut_tip(
                                "d",
                                if split {
                                    self.t("合并分屏", "Unsplit")
                                } else {
                                    self.t("向右分屏", "Split right")
                                },
                            )))
                            .on_click(cx.listener(|ui, _, _, cx| ui.split(cx))),
                    )
                    .when(!split, |el| {
                        el.child(
                            p.icon_button("split-down", SPLIT_DOWN)
                                .tooltip(p.tip(self.t("向下分屏", "Split down")))
                                .on_click(cx.listener(|ui, _, _, cx| ui.split_toward(true, cx))),
                        )
                    })
                    .child(
                        p.icon_button("find", SEARCH)
                            .tooltip(p.tip(self.shortcut_tip("f", self.t("查找", "Find"))))
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_find(cx))),
                    )
                    .child(
                        p.icon_button("copy", COPY)
                            .tooltip(
                                p.tip(self.shortcut_tip("c", self.t("复制选区", "Copy selection"))),
                            )
                            .on_click(cx.listener(|ui, _, _, cx| ui.copy(cx))),
                    )
                    .child(
                        p.icon_button("paste", PASTE)
                            .tooltip(p.tip(self.t("粘贴  Ctrl+V", "Paste  Ctrl+V")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.paste(cx))),
                    )
            })
    }

    fn pane(&self, tab: &Tab, split: bool, cx: &Context<Self>) -> Stateful<Div> {
        let id = tab.id;
        let active = self.active() == Some(id);
        let p = self.prefs.appearance.theme(false);
        let live = tab.live();
        let show_grid = matches!(tab.process, Process::Open(_));
        let hint = match &tab.process {
            Process::Starting => Some(self.t("正在创建终端…", "Opening terminal…").to_owned()),
            Process::Failed(e) => Some(e.clone()),
            Process::Open(session) if session.done() => {
                let code = session
                    .code()
                    .map(|i| format!(" ({i})"))
                    .unwrap_or_default();
                let hint = if session.code() != Some(0) && Tool::CLIS.contains(&tab.tool) {
                    self.t("  请检查程序安装和 PATH", "  Check installation and PATH")
                } else {
                    ""
                };
                Some(format!(
                    "{}{code}{hint}",
                    self.t("进程已退出", "Process exited")
                ))
            }
            _ => None,
        };
        let tool = tab.tool;
        col()
            .id(("pane", id))
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(self.prefs.appearance.background(self.prefs.light)))
            .when(split, |el| {
                el.border_1()
                    .border_color(rgb(if active { p.accent } else { p.line }))
                    .child(
                        row()
                            .flex_none()
                            .h(px(29.))
                            .px(px(12.))
                            .gap(px(8.))
                            .bg(rgb(p.rail))
                            .child(dot(if active { p.accent } else { p.muted }))
                            .child(text(
                                format!("{}  {}", self.prefs.tool_label(tool), id),
                                12.,
                                p.sub,
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |ui, _, _, cx| ui.focus_tab(id, cx)),
                            ),
                    )
            })
            .when(show_grid, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .px(px(12.))
                        .py(px(9.))
                        .child(self.surface(id, cx)),
                )
            })
            .when_some(hint, |el, hint| {
                el.child(
                    row()
                        .px(px(14.))
                        .py(px(10.))
                        .gap(px(8.))
                        .flex_none()
                        .bg(rgb(p.rail))
                        .child(
                            text(&hint, 13., p.sub)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .id(("process-status", id))
                                .tooltip(p.tip(hint)),
                        )
                        .when(!live, |el| {
                            el.child(
                                p.button(
                                    ("retry", id),
                                    if tab.resumed {
                                        self.t("重选会话", "Select session")
                                    } else {
                                        self.t("重新启动", "Relaunch")
                                    },
                                )
                                .on_click(cx.listener(
                                    move |ui, _, _, cx| {
                                        ui.relaunch(id, cx);
                                    },
                                )),
                            )
                        }),
                )
            })
    }

    fn desk(&self, p: Theme, hidden: bool, width: f32, cx: &Context<Self>) -> Div {
        let Some(layout) = self.current().filter(|l| l.left.is_some()) else {
            return col()
                .flex_1()
                .min_h_0()
                .when(!self.tabs.is_empty(), |el| {
                    el.child(self.tabs_bar(p, hidden, cx))
                })
                .child(self.welcome(p, hidden, cx));
        };
        let panes = [layout.left, layout.right]
            .into_iter()
            .flatten()
            .filter_map(|id| self.tab(id))
            .map(|tab| self.pane(tab, layout.right.is_some(), cx));
        let content = row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .when(layout.vertical, |r| r.flex_col())
            .gap(px(3.))
            .bg(rgb(p.line))
            .children(panes);
        col()
            .flex_1()
            .min_h_0()
            .child(self.tabs_bar(p, hidden, cx))
            .child(self.with_agent_pane(content, width, p, cx))
    }

    fn recent(&self, p: Theme, cx: &Context<Self>) -> Div {
        let mut entries = self
            .prefs
            .history
            .iter()
            .filter(|l| self.history_filter.is_none_or(|id| id == l.project))
            .enumerate()
            .filter_map(|(i, entry)| {
                let project = entry.project;
                let item = self.prefs.project(project)?;
                let tool = entry.tool;
                Some(
                    row()
                        .id(("launch", i))
                        .h(px(68.))
                        .flex_none()
                        .gap(px(14.))
                        .border_b_1()
                        .border_color(rgb(p.line))
                        .cursor_pointer()
                        .rounded_md()
                        .px(px(12.))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(icon(TERMINAL, 19., p.accent))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(
                                    text(
                                        format!(
                                            "{}    /    {}",
                                            item.name,
                                            self.prefs.tool_label(tool)
                                        ),
                                        14.,
                                        p.text,
                                    )
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    text(item.path.display().to_string(), 12., p.muted).truncate(),
                                ),
                        )
                        .child(text(entry.when.clone(), 12., p.sub))
                        .child(icon(ARROW, 16., p.accent))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.choose(project, cx);
                            ui.launch(tool, false, cx);
                        })),
                )
            })
            .peekable();
        let note = self.t(
            "仅记录最近 50 次启动，点击条目创建新会话。不保存终端内容。",
            "Last 50 launches. Click to start a new session. No terminal output is stored.",
        );
        let empty = entries.peek().is_none();
        let heading = row()
            .justify_between()
            .gap(px(12.))
            .flex_none()
            .child(text(note, 13., p.sub).min_w_0().flex_1())
            .when(!empty, |el| {
                el.child(
                    p.button("clear", self.t("清空记录", "Clear history"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.ask(Confirm::Clear, cx))),
                )
            });
        col()
            .flex_1()
            .min_h_0()
            .p(px(24.))
            .gap(px(18.))
            .child(heading)
            .when(empty, |el| {
                el.child(
                    col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(17.))
                        .child(icon(HISTORY, 36., p.muted))
                        .child(text(
                            self.t("还没有启动记录", "No launches yet"),
                            16.,
                            p.sub,
                        ))
                        .child(
                            p.button("first", self.t("新建终端", "New terminal"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(id) = ui.history_filter {
                                        ui.choose(id, cx);
                                    }
                                    ui.new_shell(cx);
                                })),
                        ),
                )
            })
            .when(!empty, |el| {
                el.child(
                    col()
                        .id("recent-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(entries),
                )
            })
    }
}

impl Workspace {
    fn confirmation(&self, action: &Confirm, p: Theme, cx: &Context<Self>) -> Div {
        let (title, body, verb) = match action {
            Confirm::Close(id) => (
                self.t("关闭会话？", "Close this session?"),
                format!("#{id}  ·  {}", self.t("此终端中运行的进程将结束。", "Running programs in this terminal will stop.")),
                self.t("关闭会话", "Close session"),
            ),
            Confirm::Quit if self.files.has_unsaved(None) => (
                self.t("仍有文件未保存","Unsaved files"),
                self.t("退出会丢弃所有未保存的文件草稿，并关闭活动终端。","Quitting discards unsaved file edits and closes running terminals.").to_owned(),
                self.t("放弃编辑并退出","Discard and quit"),
            ),
            Confirm::Quit => (
                self.t("退出 FarDock？", "Quit FarDock?"),
                self.t(
                    "所有项目的活动终端都将关闭，进程不会在后台继续运行。",
                    "All active terminals will close. Processes will not continue in the background.",
                ).to_owned(),
                self.t("退出", "Quit"),
            ),
            Confirm::Remove(id) if self.files.has_unsaved(Some(*id)) => (
                self.t("移除有未保存编辑的项目？","Remove project with unsaved files?"),
                format!("{} · {}",self.prefs.project(*id).map_or("",|p|p.name.as_str()),self.t("未保存的文件草稿将丢失，终端和启动记录也会移除。磁盘文件不变。","File drafts, terminals and launch history will be removed. Disk files stay unchanged.")),
                self.t("放弃编辑并移除","Discard and remove"),
            ),
            Confirm::Remove(id) => (
                self.t("移除项目？", "Remove project?"),
                format!("{} — {}", self.prefs.project(*id).map(|item|format!("{}  ·  {}",item.name,item.path.display())).unwrap_or_default(), self.t(
                    "关闭该项目的终端并移除启动记录，不会删除磁盘文件。",
                    "This closes its terminals and removes its history. Files on disk are not deleted.",
                )),
                self.t("移除项目", "Remove project"),
            ),
            Confirm::RemoveFolder(id) => (
                self.t("删除目录？","Delete folder?"),
                format!("{} · {}",self.prefs.folder(*id).map(|f|f.name.as_str()).unwrap_or(""),
                   self.t("子目录和终端将移至上一级，保留项目、会话和磁盘文件。",
                         "Items move up one level. Projects, sessions and files are kept.")),
                self.t("删除目录","Delete folder"),
            ),
            Confirm::StopFolder(id) => (
                self.t("停止本目录终端？","Stop folder terminals?"),
                format!("{} · {} {}",self.prefs.folder(*id).map(|f|f.name.as_str()).unwrap_or(""),
                    self.folder_sessions(*id).len(),
                    self.t("个运行中的终端将关闭，含子目录。","active terminals will close, including subfolders.")),
                self.t("停止终端","Stop terminals"),
            ),
            Confirm::RemoveProvider(id) => (
                self.t("删除供应商？","Remove provider?"),
                format!("{} — {}", self.prefs.providers.iter()
                    .find(|v| v.id == *id).map(|v|v.name.as_str()).unwrap_or(""),
                    self.t("将移除该记录及其保存的密钥；不会删除外部配置文件。",
                           "Removes the entry and its saved key, never an external file.")),
                self.t("删除","Delete"),
            ),
            Confirm::ProviderDefault(tool,id)=>self.provider_default_confirmation(*tool,*id),
            Confirm::AgentHooks(plan) => plan.description(self),
            Confirm::Clear => (
                if self.history_filter.is_some() {
                    self.t("清空此项目的启动记录？", "Clear history for this project?")
                } else {
                    self.t("清空全部启动记录？", "Clear all launch history?")
                },
                self.t("不会关闭现有会话。", "Your active sessions will stay open.").to_owned(),
                self.t("清空", "Clear"),
            ),
            Confirm::Paste(id, content) => (
                self.t("粘贴多行内容？", "Paste multiple lines?"),
                format!("#{id} · {} · {} {}",
                    self.t("换行可能会执行命令", "Newlines may execute commands"),
                    content.chars().count(),
                    self.t("字符", "characters")
                ),
                self.t("粘贴", "Paste"),
            ),
        };
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000099))
            .child(
                col()
                    .w(px(456.))
                    .bg(rgb(p.panel))
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(p.line))
                    .p(px(26.))
                    .gap(px(13.))
                    .child(text(title, 20., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(body, 14., p.sub).line_height(px(22.)))
                    .child(
                        row()
                            .justify_end()
                            .mt(px(12.))
                            .gap(px(10.))
                            .child(
                                p.button("cancel", self.t("取消  Esc", "Cancel  Esc"))
                                    .on_click(cx.listener(|ui, _, w, cx| ui.answer(false, w, cx))),
                            )
                            .child(
                                p.button("accept", verb)
                                    .text_color(rgb(if matches!(action, Confirm::Paste(..)) {
                                        p.accent
                                    } else {
                                        p.red
                                    }))
                                    .on_click(cx.listener(|ui, _, w, cx| ui.answer(true, w, cx))),
                            ),
                    ),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(16. * f32::from(self.prefs.appearance.general.size) / 13.));
        let p = self.prefs.appearance.theme(self.prefs.light);
        let root = col()
            .size_full()
            .track_focus(&self.focus)
            .overflow_hidden()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .font_family(self.prefs.appearance.ui_font().to_owned())
            .text_size(gpui::rems(14. / 16.))
            .on_mouse_move(cx.listener(|ui, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    ui.slider_move(e.position.x.into(), cx);
                } else {
                    ui.slider_end(cx);
                }
                ui.resize_dock(e, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ui, _, _, cx| {
                    ui.slider_end(cx);
                    ui.finish_resize(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|ui, _, _, cx| {
                    ui.slider_end(cx);
                    ui.finish_resize(cx);
                }),
            )
            .on_key_down(cx.listener(Self::key_down))
            .capture_any_mouse_up(cx.listener(Self::mouse_tab_shortcut))
            .child(self.title_bar(window, p, cx));
        if self.restoring {
            return root.child(
                text(
                    self.t(
                        "正在备份原配置并恢复…",
                        "Backing up current settings and restoring…",
                    ),
                    14.,
                    p.text,
                )
                .m(px(32.)),
            );
        }
        let overlay = if let Some(confirm) = &self.confirm {
            Some(self.confirmation(confirm, p, cx))
        } else if let Some(editor) = &self.editor {
            Some(self.editor_view(editor, p, cx))
        } else {
            self.provider_details(p, cx)
        };
        let viewport = f32::from(window.viewport_size().width);
        let panel = self.prefs.panel.filter(|_| self.page == Page::Desk);
        let (side, dock) = crate::dock::widths(
            viewport,
            self.compact,
            self.prefs.left_width,
            panel.map(|_| self.dock_width()),
        );

        self.sync_agent_owner();
        let body = match self.page {
            Page::Desk => self
                .desk(p, side == 0., viewport - side - dock - 48., cx)
                .into_any_element(),
            Page::History => self.recent(p, cx).into_any_element(),
            Page::Settings => self
                .settings(
                    p,
                    window.viewport_size().width,
                    window.viewport_size().height,
                    cx,
                )
                .into_any_element(),
        };
        let main = col()
            .min_w_0()
            .flex_1()
            .h_full()
            .when(
                self.page == Page::History || (self.page == Page::Desk && self.tabs.is_empty()),
                |el| el.child(self.header(p, side == 0., cx)),
            )
            .when_some(self.storage_error.as_ref(), |el, err| {
                el.child(
                    text(
                        format!(
                            "{}: {}",
                            self.t(
                                "配置可能被占用或无法读写，本次更改可能不会保存",
                                "Workspace busy or unavailable. Changes may not persist"
                            ),
                            err
                        ),
                        13.,
                        p.red,
                    )
                    .bg(rgb(p.panel))
                    .px(px(15.))
                    .py(px(8.))
                    .flex_none()
                    .truncate(),
                )
            })
            .child(body);
        let workspace = row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(main)
            .when_some(panel, |el, tab| {
                el.child(self.divider(false, dock, p, cx))
                    .child(self.dock(tab, dock, cx))
            })
            .when(self.page != Page::Settings, |el| {
                el.child(self.tool_rail(p, side == 0., cx))
            });
        let right = col()
            .min_w_0()
            .flex_1()
            .h_full()
            .child(workspace)
            .when(self.bar_height() > 0., |el| {
                el.child(self.info_bar(viewport - side, p, cx))
            });
        let content = row()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .when(self.page == Page::Settings, |el| {
                el.child(self.settings_sidebar(p, cx))
            })
            .when(self.page != Page::Settings && side > 0., |el| {
                el.child(self.sidebar(side, p, cx))
                    .child(self.divider(true, side, p, cx))
            })
            .child(right)
            .when_some(self.message.clone(), |el, msg| {
                el.child(
                    row()
                        .absolute()
                        .bottom(px(16. + self.bar_height()))
                        .right(px(26.))
                        .rounded_lg()
                        .px(px(14.))
                        .py(px(10.))
                        .shadow_lg()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .child(text(msg, 13., p.text)),
                )
            })
            .when(self.git.log_open() && self.page == Page::Desk, |el| {
                el.child(self.log_view(
                    p,
                    side,
                    viewport,
                    f32::from(window.viewport_size().height),
                    cx,
                ))
            })
            .children(self.hook_toast(p, cx))
            .when_some(overlay, |el, overlay| el.child(overlay))
            .when_some(self.menu.as_ref(), |el, menu| {
                el.child(self.context_menu(menu, p, f32::from(window.viewport_size().height), cx))
            });
        root.child(content)
    }
}
