use gpui::{Div, FontWeight, MouseButton, Render, Stateful, Window, div, prelude::*, px, rgb};

use crate::{
    model::Tool,
    settings::mix,
    style::*,
    workspace::{Confirm, Page, Process, Tab, Workspace},
};

fn well_corners(color: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut corners = gpui::PathBuilder::fill();
            for (origin, horizontal, vertical) in [
                (bounds.origin, 1., 1.),
                (bounds.top_right(), -1., 1.),
                (bounds.bottom_left(), 1., -1.),
                (bounds.bottom_right(), -1., -1.),
            ] {
                let along = gpui::point(px(horizontal * 8.), px(0.));
                let down = gpui::point(px(0.), px(vertical * 8.));
                corners.move_to(origin);
                corners.line_to(origin + along);
                corners.cubic_bezier_to(
                    origin + down,
                    origin + along * 0.448,
                    origin + down * 0.448,
                );
                corners.close();
            }
            if let Ok(path) = corners.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Workspace {
    pub(crate) fn reveal_sidebar(&self, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        p.icon_button("rail", PANEL)
            .tooltip(p.tip(self.shortcut_tip("b", self.t("切换侧栏", "Toggle sidebar"))))
            .on_click(cx.listener(|ui, _, window, cx| {
                ui.toggle_sidebar(window, cx);
            }))
    }

    fn recent_header(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        let label = self.t("启动记录", "Recent launches");
        let title = self
            .history_filter
            .and_then(|id| self.prefs.project(id))
            .map_or_else(
                || label.into(),
                |item| format!("{label}   /   {}", item.name),
            );
        row()
            .flex_none()
            .h(px(49.))
            .px(px(16.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(p.line))
            .when(hidden, |el| el.child(self.reveal_sidebar(p, cx)))
            .child(
                text(title, 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                p.button("desk", self.t("返回工作台", "Back to workspace"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Desk, cx))),
            )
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
                "双击侧栏项目启动",
                "Double-click a project in the sidebar to start.",
            )
            .to_owned()
        } else if self.lang() == crate::model::Language::Chinese {
            format!("{key} 新建终端，或双击侧栏项目启动")
        } else {
            format!("Press {key} to create a terminal, or double-click a project in the sidebar.")
        };
        let terminal = self.terminal_theme();
        let light = terminal.light_surface();
        let (start, end, icon_color) = if light {
            (0x111827, 0x030712, 0xf9fafb)
        } else {
            (
                mix(terminal.bg, terminal.text, 22),
                mix(terminal.bg, terminal.text, 12),
                terminal.sub,
            )
        };
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .px(px(20.))
            .gap(px(8.))
            .bg(rgb(palette.background))
            .relative()
            .child(
                row()
                    .size(px(72.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(22.))
                    .bg(sheen(start, end))
                    .border_1()
                    .border_color(rgb(mix(start, icon_color, 14)))
                    .shadow_md()
                    .child(terminal.status(symbols::TERMINAL, 36., icon_color)),
            )
            .child(
                text(
                    self.t("无活跃终端", "No active terminal"),
                    14.,
                    terminal.text,
                )
                .mt(px(3.))
                .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(hint, 12., terminal.sub)
                    .text_center()
                    .max_w(px(265.))
                    .line_height(gpui::rems(20. / 16.)),
            )
            .child(
                p.primary("open-terminal")
                    .h(px(32.))
                    .mt(px(8.))
                    .px(px(12.))
                    .rounded(px(10.))
                    .text_size(gpui::rems(12. / 16.))
                    .child(if no_project {
                        self.t("新建终端", "New terminal")
                    } else {
                        self.t("打开终端", "Open terminal")
                    })
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(id) = ui.project_id() {
                            ui.open_terminal(id, cx);
                        } else {
                            ui.new_shell(cx);
                        }
                    })),
            )
    }

    pub(crate) fn pane(&self, tab: &Tab, cx: &Context<Self>) -> Stateful<Div> {
        let id = tab.id;
        let p = self.terminal_theme();
        let live = tab.live();
        let show_grid = matches!(tab.process, Process::Open(_));
        let hint = match &tab.process {
            Process::Starting => Some(self.t("正在创建终端…", "Opening terminal…").to_owned()),
            Process::Failed(e) => Some(e.clone()),
            Process::Open(s) if s.is_plugin() && s.done() && s.code().is_none() => Some(
                self.t(
                    "插件终端已断开，未收到退出码",
                    "Plugin terminal disconnected without an exit code",
                )
                .to_owned(),
            ),
            Process::Open(s) if s.is_plugin() && !s.done() && !s.writable() => Some(
                self.t("插件终端 · 只读", "Plugin terminal · Read-only")
                    .to_owned(),
            ),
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
        col()
            .id(("pane", id))
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(p.bg))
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
                        .when(!live && !tab.is_plugin(), |el| {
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
        let placement = self.prefs.workspace_layout;
        let renaming = self
            .tree_edit
            .as_ref()
            .is_some_and(|edit| edit.tab.is_some());
        let show_tabs = (self.has_file_tabs() || !self.desktop.groups.is_empty())
            && (self.prefs.appearance.splits.workspans
                || self.find.is_some()
                || self.file_pane_visible()
                || self.current().is_none())
            && (!placement.tabs_hidden || self.find.is_some() || renaming);
        let desk = col()
            .flex_1()
            .min_h_0()
            .when(self.tabs_bottom(), |el| el.flex_col_reverse())
            .when(show_tabs, |el| el.child(self.tabs_bar(hidden, width, cx)));
        if let Some(pane) = self.file_pane(cx) {
            return desk.child(pane);
        }
        let Some(layout) = self.current() else {
            let welcome = self.welcome(p, hidden, cx);
            let terminal = self.terminal_theme();
            return desk.child(welcome.when(hidden && !show_tabs, |el| {
                let right = placement.sidebar_right;
                el.child(
                    self.reveal_sidebar(terminal, cx)
                        .absolute()
                        .top(px(6.))
                        .when(right, |button| button.right(px(8.)))
                        .when(!right, |button| button.left(px(8.)))
                        .bg(rgb(terminal.panel)),
                )
            }));
        };
        desk.child(self.terminal_panes(
            layout,
            width,
            hidden && !show_tabs,
            self.terminal_theme(),
            cx,
        ))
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
                        .child(p.symbol(symbols::TERMINAL, 19.))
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
                        .child(p.symbol(symbols::HISTORY, 36.))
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
            Confirm::Reopen => (
                self.t("恢复上次会话", "Restore previous session"),
                format!(
                    "{} {} {}",
                    self.t("上次退出时有", "Restore"),
                    self.reopen_count(),
                    self.t(
                        "个终端标签未关闭，是否恢复？可验证的会话将尝试续聊，其余标签将按原配置重启，包括启动命令和参数。",
                        "open terminal tabs? Verified sessions will try to resume. Others will restart with their startup commands and arguments.",
                    )
                ),
                self.t("恢复", "Restore"),
            ),
            Confirm::LegacyImport(_) => (
                self.t("升级 CLI-Manager 架构", "Upgrade CLI-Manager architecture"),
                self.t(
                    "检测到旧版 CLI-Manager 数据。进入预览可核对项目、模板、用户设置、价格、代理及供应商密钥。",
                    "Legacy CLI-Manager data found. Preview projects, templates, preferences, prices, proxies and provider keys.",
                )
                .to_owned(),
                self.t("进入预览", "Open preview"),
            ),
            Confirm::LegacyImportChooseDirectory => (
                self.t("导入旧版 CLI-Manager 数据", "Import legacy CLI-Manager data"),
                self.t(
                    "检测到旧版 CLI-Manager 安装。选择继续后，请在现有导入流程中选择数据目录并核对预览。",
                    "A legacy CLI-Manager installation was detected. Continue to choose its data folder and review the existing import preview.",
                )
                .to_owned(),
                self.t("选择数据目录", "Choose data folder"),
            ),
            Confirm::DiscardTask(id) if self.tab(*id).is_some_and(Tab::live)=>(
                self.t("丢弃后台任务？","Discard background task?"),
                self.t("确定丢弃这个后台任务吗？任务将立即终止。","This will terminate the background process immediately.").into(),
                self.t("丢弃","Discard"),
            ),
            Confirm::DiscardTask(_)=>(
                self.t("删除后台任务记录？","Delete task record?"),
                self.t("删除已结束的标签，不会删除 CLI 会话历史。","Remove the finished tab without deleting CLI history.").into(),
                self.t("删除","Delete"),
            ),
            Confirm::ArchiveSessions{body,..} => (
                self.t("删除历史会话","Delete session"),
                body.clone(),
                self.t("删除","Delete"),
            ),
            Confirm::CloseDocuments(request) => (
                self.t("放弃未保存的修改？","Discard unsaved changes?"),
                request.description(self),
                self.t("放弃并关闭","Discard and close"),
            ),
            Confirm::ReplaceFiles(batch) => (
                self.t("替换同名文件或目录？","Replace existing items?"),
                batch.description(self),
                self.t("移到回收站并替换","Trash and replace"),
            ),
            Confirm::Trash(selection) if cfg!(target_os = "macos") => (
                self.t("移到废纸篓？","Move to Trash?"),
                selection.description(self),
                self.t("移到废纸篓","Move to Trash"),
            ),
            Confirm::Trash(selection) => (
                self.t("移到回收站？","Move to Recycle Bin?"),
                selection.description(self),
                self.t("移到回收站","Move to Recycle Bin"),
            ),
            Confirm::TerminatePlugin(id) => (
                self.t("结束插件会话？", "Terminate plugin session?"),
                format!("{} · {}",self.tab(*id).map_or("", |tab| tab.shell_label.as_str()), self.t(
                    "将请求后端终止任务。如只需断开，请取消并关闭标签。",
                    "This requests termination. To disconnect instead, cancel and close the tab.")),
                self.t("请求终止","Request termination"),
            ),
            Confirm::Quit if self.files.has_unsaved(None) => (
                self.t("仍有文件未保存","Unsaved files"),
                self.t("退出会丢弃所有未保存的文件草稿，并关闭活动终端。","Quitting discards unsaved file edits and closes running terminals.").to_owned(),
                self.t("放弃编辑并退出","Discard and quit"),
            ),
            Confirm::Quit => (
                self.t("退出 CLI-Manager？", "Quit CLI-Manager?"),
                self.t(
                    "退出将结束本地终端并断开插件终端。选择「转入后台」只会最小化 CLI-Manager，任务将继续运行。",
                    "Quit stops local terminals and disconnects plugin terminals. Background minimizes CLI-Manager and keeps tasks running.",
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
            Confirm::StopFolder(id, ids) => (
                self.t("停止本目录终端？","Stop folder terminals?"),
                format!("{} · {} {}",self.prefs.folder(*id).map(|f|f.name.as_str()).unwrap_or(""),
                    ids.len(),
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
            Confirm::NativeHooks(plan) => plan.description(self),
            Confirm::Clear => (
                if self.history_filter.is_some() {
                    self.t("清空此项目的启动记录？", "Clear history for this project?")
                } else {
                    self.t("清空全部启动记录？", "Clear all launch history?")
                },
                self.t("不会关闭现有会话。", "Your active sessions will stay open.").to_owned(),
                self.t("清空", "Clear"),
            ),
        };
        let updating_hooks = matches!(action,Confirm::NativeHooks(plan) if !plan.removing());
        let destructive = !updating_hooks
            && !matches!(
                action,
                Confirm::Reopen
                    | Confirm::LegacyImport(_)
                    | Confirm::LegacyImportChooseDirectory
                    | Confirm::ProviderDefault(..)
                    | Confirm::AgentHooks(_)
            );
        let light = p.light_surface();
        let color = if destructive { p.red } else { p.primary };
        let glyph = match action {
            Confirm::Reopen => TERMINAL,
            Confirm::LegacyImport(_) | Confirm::LegacyImportChooseDirectory => FOLDER,
            Confirm::Quit | Confirm::StopFolder(..) | Confirm::TerminatePlugin(_) => STOP,
            Confirm::ProviderDefault(..) | Confirm::AgentHooks(_) => GEAR,
            Confirm::NativeHooks(_) if updating_hooks => GEAR,
            _ => TRASH,
        };
        let legacy = matches!(action, Confirm::LegacyImport(_));
        let scroll_body = legacy || body.chars().count() > 240 || body.contains('\n');
        let badge_bg = mix(p.panel, color, if light { 10 } else { 18 });
        let badge_border = mix(p.panel, color, if light { 22 } else { 30 });
        let card_border = mix(p.panel, p.line, if light { 78 } else { 90 });
        let header_title = match action {
            Confirm::ArchiveSessions { count, .. } if *count > 0 => format!(
                "{} {count} {}",
                self.t("删除", "Delete"),
                self.t("条历史会话", "sessions")
            ),
            _ => title.to_owned(),
        };
        let cancel_label = match action {
            Confirm::Reopen => self.t("不恢复", "Don't restore"),
            Confirm::LegacyImport(_) | Confirm::LegacyImportChooseDirectory => {
                self.t("稍后再说", "Not now")
            }
            _ => self.t("取消", "Cancel"),
        };
        let header_icon = row()
            .size(px(32.))
            .flex_none()
            .justify_center()
            .rounded(px(9.))
            .bg(rgb(badge_bg))
            .border_1()
            .border_color(rgb(badge_border))
            .child(if legacy {
                p.status(symbols::DATA, 16., color)
            } else {
                icon(glyph, 16., color)
            });
        let mut body_content = col()
            .id("confirm-body")
            .px(px(20.))
            .pt(px(2.))
            .pb(px(16.))
            .gap(px(12.))
            .when(scroll_body, |el| {
                el.min_h_0().max_h(px(340.)).overflow_y_scroll()
            })
            .child(
                text(body, 13., p.sub)
                    .w_full()
                    .min_w_0()
                    .line_height(gpui::rems(20. / 16.))
                    .flex_none(),
            );
        if let Confirm::LegacyImport(path) = action {
            let path_text = path.display().to_string();
            let path_bg = if light {
                mix(p.panel, p.rail, 72)
            } else {
                mix(p.panel, p.bg, 56)
            };
            let path_border = mix(path_bg, p.line, if light { 75 } else { 85 });
            body_content = body_content
                .child(
                    col()
                        .flex_none()
                        .gap(px(5.))
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(9.))
                        .bg(rgb(path_bg))
                        .border_1()
                        .border_color(rgb(path_border))
                        .id("legacy-confirm-path")
                        .tooltip(p.tip(path_text.clone()))
                        .child(
                            row()
                                .gap(px(5.))
                                .child(icon(FOLDER, 12., p.muted))
                                .child(
                                    text(self.t("检测到的旧版数据目录", "Detected legacy data folder"), 11., p.muted)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        )
                        .child(
                            text(path_text, 12., p.text)
                                .font_family(self.prefs.appearance.mono_font().to_owned())
                                .truncate()
                                .min_w_0(),
                        ),
                )
                .child(
                    row()
                        .flex_none()
                        .items_start()
                        .gap(px(7.))
                        .child(
                            div()
                                .mt(px(2.))
                                .flex_none()
                                .child(icon(CHECK, 13., p.green)),
                        )
                        .child(
                            text(
                                self.t(
                                    "只读预览，不会修改旧数据库；需在预览中再次确认后才会写入当前工作区。",
                                    "Read-only preview — the legacy database is never modified, and your workspace is updated only after confirmation.",
                                ),
                                12.,
                                p.muted,
                            )
                            .flex_1()
                            .min_w_0()
                            .line_height(gpui::rems(18. / 16.)),
                        ),
                );
        }
        let confirm_button = if destructive {
            let hover_red = mix(p.red, if light { 0 } else { 0xffffff }, 14);
            let active_red = mix(p.red, 0, 22);
            row()
                .id("accept")
                .h(px(32.))
                .px(px(16.))
                .justify_center()
                .rounded(px(8.))
                .flex_none()
                .cursor_pointer()
                .bg(rgb(p.red))
                .text_color(rgb(0xffffff))
                .text_size(gpui::rems(13. / 16.))
                .font_weight(FontWeight::MEDIUM)
                .hover(move |s| s.bg(rgb(hover_red)))
                .active(move |s| s.bg(rgb(active_red)))
                .child(verb)
                .on_click(cx.listener(|ui, _, w, cx| ui.answer(true, w, cx)))
        } else {
            p.primary("accept")
                .h(px(32.))
                .px(px(16.))
                .rounded(px(8.))
                .text_size(gpui::rems(13. / 16.))
                .font_weight(FontWeight::MEDIUM)
                .child(verb)
                .on_click(cx.listener(|ui, _, w, cx| ui.answer(true, w, cx)))
        };
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(if light { 0x0f172a70 } else { 0x0000009e }))
            .child(
                col()
                    .w(px(if legacy { 468. } else { 432. }))
                    .max_w(gpui::relative(0.92))
                    .max_h(gpui::relative(0.86))
                    .min_h_0()
                    .overflow_hidden()
                    .shadow_lg()
                    .bg(rgb(p.panel))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgb(card_border))
                    .child(
                        row()
                            .flex_none()
                            .when(legacy, |el| el.items_start())
                            .gap(px(12.))
                            .px(px(20.))
                            .pt(px(18.))
                            .pb(px(10.))
                            .child(header_icon)
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        text(header_title, 15., p.text)
                                            .min_w_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .line_height(gpui::rems(21. / 16.)),
                                    )
                                    .when(legacy, |el| {
                                        el.child(
                                            text(
                                                self.t(
                                                    "单向只读迁移引导",
                                                    "One-way read-only migration",
                                                ),
                                                12.,
                                                p.muted,
                                            )
                                            .line_height(gpui::rems(1.)),
                                        )
                                    }),
                            )
                            .child(
                                row()
                                    .id("confirm-close")
                                    .size(px(28.))
                                    .flex_none()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .tooltip(p.tip(self.t("关闭 (Esc)", "Close (Esc)")))
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .active(move |s| s.bg(rgb(p.pressed)))
                                    .child(icon(CROSS, 14., p.muted))
                                    .on_click(cx.listener(|ui, _, w, cx| ui.answer(false, w, cx))),
                            ),
                    )
                    .child(body_content)
                    .child(
                        row()
                            .flex_none()
                            .flex_wrap()
                            .px(px(20.))
                            .pt(px(4.))
                            .pb(px(18.))
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                p.button("cancel", cancel_label)
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded(px(8.))
                                    .text_size(gpui::rems(13. / 16.))
                                    .border_color(rgb(p.line))
                                    .bg(rgb(p.panel))
                                    .tooltip(p.tip("Esc"))
                                    .on_click(cx.listener(|ui, _, w, cx| ui.answer(false, w, cx))),
                            )
                            .when(
                                matches!(action, Confirm::Quit)
                                    && !self.files.has_unsaved(None)
                                    && self.tabs.iter().any(Tab::live),
                                |e| {
                                    e.child(
                                        p.button("keep-running", self.t("转入后台", "Background"))
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded(px(8.))
                                            .text_size(gpui::rems(13. / 16.))
                                            .border_color(rgb(p.line))
                                            .bg(rgb(p.panel))
                                            .on_click(
                                                cx.listener(|ui, _, w, cx| {
                                                    ui.background_all(w, cx)
                                                }),
                                            ),
                                    )
                                },
                            )
                            .child(confirm_button),
                    ),
            )
    }
}

impl Workspace {
    /// 主窗口与统计长图的临时窗口共用，两处的字体和字号必须一致。
    pub(crate) fn root(&self, p: Theme, window: &mut Window) -> Div {
        window.set_rem_size(px(16. * f32::from(self.prefs.appearance.general.size) / 13.));
        col()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .font_family(self.interface_font().to_owned())
            .text_size(gpui::rems(13. / 16.))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.zoomed_pane = self.zoomed_pane.filter(|id| {
            self.page == Page::Desk
                && self.current().is_some_and(|layout| {
                    layout.split()
                        && layout
                            .focus
                            .and_then(|t| layout.root.leaf(t))
                            .is_some_and(|l| l.id == *id)
                })
        });
        if !cx.has_active_drag() {
            self.drop_hint = None;
        }
        self.sync_tab_strips();
        let p = self.prefs.appearance.theme(self.prefs.light);
        let root = self
            .root(p, window)
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|ui, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    ui.slider_move(e.position.x.into(), cx);
                } else {
                    ui.slider_end(cx);
                }
                ui.resize_dock(e, cx);
                ui.resize_sessions(e, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ui, _, _, cx| {
                    ui.slider_end(cx);
                    ui.finish_resize(cx);
                    ui.finish_sessions_resize(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|ui, _, _, cx| {
                    ui.slider_end(cx);
                    ui.finish_resize(cx);
                    ui.finish_sessions_resize(cx);
                }),
            )
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .capture_any_mouse_up(cx.listener(Self::mouse_tab_shortcut))
            .child(self.title_bar(window, p, cx));
        if self.restoring {
            return root.child(
                text(
                    if self.saving_tabs {
                        self.t("正在保存终端标签…", "Saving terminal tabs…")
                    } else {
                        self.t(
                            "正在备份原配置并恢复…",
                            "Backing up current settings and restoring…",
                        )
                    },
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
            self.file_creation_dialog(p, cx)
                .or_else(|| self.provider_details(p, cx))
        };
        let viewport = f32::from(window.viewport_size().width);
        self.prepare_settings(viewport, cx);
        let p = if self.page == Page::Settings {
            p.settings_surface()
        } else {
            p
        };
        let layout = self.prefs.workspace_layout;
        let show_tools = self.show_workspace_tools();
        let inset = self.page.well_inset(window.is_fullscreen());
        let widths = self.workspace_widths(window);
        self.prepare_document(widths.terminal, cx);
        let side = widths.sidebar;
        // 终端全屏是临时隐藏，不显示侧栏的唤回按钮和替代入口。
        let hidden = side == 0. && !self.immersive;
        let dock = widths.dock;
        let panel = self.prefs.panel.filter(|_| dock > 0.);

        self.sync_agent_owner();
        self.wake_linked_estimate();
        self.wake_daily_usage();
        let body = match self.page {
            Page::Desk => self.desk(p, hidden, widths.terminal, cx).into_any_element(),
            Page::History => self.recent(p, cx).into_any_element(),
            Page::Sessions => self
                .history_workspace(p, widths.terminal, window.viewport_size().height, cx)
                .into_any_element(),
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
            .when(self.page == Page::Settings, |main| main.bg(rgb(p.bg)))
            .flex_1()
            .h_full()
            .when(self.page == Page::History, |el| {
                el.child(self.recent_header(p, hidden, cx))
            })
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
            .when(layout.panel_left && show_tools, |el| el.flex_row_reverse())
            .child(main)
            .when_some(panel, |el, tab| {
                el.child(self.divider(false, dock, self.side_theme(), cx))
                    .child(self.dock(tab, dock, cx))
            })
            .when(show_tools, |el| {
                el.child(self.tool_rail(hidden, window.is_fullscreen(), cx))
            });
        let well = col()
            .relative()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .when(self.page == Page::Desk, |well| {
                well.bg(rgb(self.prefs.appearance.background(self.prefs.light)))
                    .overflow_hidden()
            })
            .child(workspace)
            .when(self.bar_height() > 0., |el| {
                el.child(self.info_bar(viewport - side - inset * 2., cx))
            })
            .when(inset > 0., |well| well.child(well_corners(p.bg)));
        let right = col().min_w_0().flex_1().h_full().p(px(inset)).child(well);
        let content = row()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .when(self.page != Page::Settings && layout.sidebar_right, |el| {
                el.flex_row_reverse()
            })
            .when(self.page == Page::Settings, |el| {
                el.child(self.settings_sidebar(p, cx))
            })
            .when(self.page != Page::Settings && side > 0., |el| {
                el.child(
                    self.sidebar(side, p, cx)
                        .relative()
                        .when(side > crate::dock::COMPACT_SIDEBAR, |sidebar| {
                            sidebar.child(self.divider(true, side, p, cx))
                        }),
                )
            })
            .child(right)
            .when_some(self.message.clone(), |el, msg| {
                el.child(
                    row()
                        .absolute()
                        .gap(px(9.))
                        .max_w(px(460.))
                        .bottom(px(16. + self.bar_height()))
                        .right(px(26.))
                        .rounded_lg()
                        .px(px(14.))
                        .py(px(10.))
                        .shadow_lg()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .child(dot(p.accent))
                        .child(
                            text(msg, 13., p.text)
                                .min_w_0()
                                .line_height(gpui::rems(19. / 16.)),
                        ),
                )
            })
            .when(
                self.git.log_open() && self.page == Page::Desk && !layout.panel_hidden,
                |el| {
                    el.child(self.log_view(
                        self.terminal_theme(),
                        side,
                        viewport,
                        f32::from(window.viewport_size().height),
                        cx,
                    ))
                },
            )
            .when(overlay.is_none(), |el| {
                el.children(self.hook_toast(p, window.viewport_size(), cx))
            })
            .children(self.resume_dialog(p, cx))
            .children(self.market_source_dialog(p, cx))
            .children(self.tab_hover_card(cx))
            .children(self.app_memory_card(cx))
            .when_some(self.commands.as_ref(), |el, commands| {
                el.child(self.command_view(commands, p, cx))
            })
            .when_some(overlay, |el, overlay| el.child(overlay))
            .when_some(self.menu.as_ref(), |el, menu| {
                if menu.quick.is_some() {
                    el.child(self.quick_templates(window.viewport_size(), cx))
                } else if menu.tasks {
                    el.child(self.tasks_popover(menu.position, window.viewport_size(), cx))
                } else if let Some(cursor) = menu.layout {
                    el.child(self.layout_menu(cursor, p, window, cx))
                } else if let Some(tab) = &menu.tab {
                    el.child(self.tab_menu(tab, menu.position, p, window.viewport_size(), cx))
                } else if let Some(documents) = &menu.documents {
                    el.child(self.document_menu(documents, menu.position, p, cx))
                } else if let Some(files) = &menu.files {
                    el.child(self.file_menu(files, menu.position, p, window.viewport_size(), cx))
                } else {
                    el.child(self.context_menu(
                        menu,
                        p,
                        f32::from(window.viewport_size().height),
                        cx,
                    ))
                }
            });
        root.child(content)
            .children(self.plugin_popup(p, window.viewport_size(), cx))
    }
}
