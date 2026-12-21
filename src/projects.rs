use crate::{
    model::{Panel, Tool},
    style::*,
    workspace::{Confirm, Page, Workspace},
};
use gpui::{Pixels, Point, anchored, deferred, prelude::*, px, rgb};
use std::path::Path;

pub struct Menu {
    pub(crate) quick: Option<crate::templates::QuickTarget>,
    pub(crate) tasks: bool,
    pub target: u64,
    pub(crate) layout: Option<usize>,
    pub(crate) tab: Option<crate::terminal_tabs::TabMenu>,
    pub(crate) files: Option<crate::files::FileMenu>,
    pub(crate) documents: Option<crate::files::DocumentMenu>,
    pub(crate) position: Point<Pixels>,
    colors: bool,
    launch: Option<Tool>,
}

impl Menu {
    pub(crate) fn layout() -> Self {
        Self {
            quick: None,
            tasks: false,
            target: 0,
            layout: Some(0),
            tab: None,
            files: None,
            documents: None,
            position: Point::default(),
            colors: false,
            launch: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Open,
    External,
    New,
    Right,
    Down,
    Clone,
    Select,
    Batch,
    Reveal,
    Files,
    Git,
    History,
    Sessions,
    Extensions,
    Pin,
    Providers,
    Edit,
    Group,
    Remove,
    StartFolder,
    StopFolder,
    Child,
    AddProject,
    Rename,
    Appearance,
}

impl Workspace {
    pub(crate) fn toggle_project_pin(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(item) = self.prefs.project_mut(id) else {
            return;
        };
        item.pinned = !item.pinned;
        if !item.pinned {
            let parent = item.parent;
            self.prefs.expand_ancestors(parent);
        }
        self.save();
        cx.notify();
    }

    pub fn folder_sessions(&self, folder: u64) -> Vec<u64> {
        let scope = self.prefs.project_ids_in(folder);
        self.tabs
            .iter()
            .filter(|t| t.live() && scope.contains(&t.project))
            .map(|t| t.id)
            .collect()
    }
    fn folder_batch_scope(&self, id: u64) -> Vec<u64> {
        let mut projects = self.prefs.project_ids_in(id);
        projects.retain(|id| self.matches_project_filter(*id));
        projects
    }
    pub fn select_for_batch(&mut self, id: u64, cx: &mut Context<Self>) {
        let projects = if self.prefs.folder(id).is_some() {
            self.folder_batch_scope(id)
        } else {
            vec![id]
        };
        if projects.iter().all(|id| self.selected.contains(id)) {
            for id in projects {
                self.selected.remove(&id);
            }
        } else {
            self.selected.extend(projects);
        }
        cx.notify();
    }
    pub fn launch_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self
            .prefs
            .order
            .iter()
            .copied()
            .filter(|id| self.selected.contains(id) && self.matches_project_filter(*id))
            .collect();
        if self.launch_batch(ids, cx) {
            self.selected.clear();
        }
    }
    pub fn start_folder(&mut self, id: u64, cx: &mut Context<Self>) {
        let projects = self.folder_batch_scope(id);
        if projects.is_empty() {
            self.show(self.t("目录中尚无终端", "No terminals in this folder"), cx);
            return;
        }
        self.launch_batch(projects, cx);
    }
    fn launch_batch(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) -> bool {
        if ids.len() + self.tabs.len() > 32 {
            self.show(
                self.t(
                    "会话总数将超过 32，未启动",
                    "32-tab limit exceeded. None started.",
                ),
                cx,
            );
            return false;
        }
        let split = self.prefs.appearance.splits;
        if split.batch && self.layout_locked(cx) {
            return false;
        }
        let anchor = self.current().and_then(|g| g.focus);
        let mut batch = None;
        for id in ids {
            self.prefs.last = Some(id);
            let before = self.tabs.len();
            self.launch_project(cx);
            if split.batch
                && let Some(new) = self.tabs.get(before).map(|t| t.id)
            {
                if let Some(pane) = batch {
                    self.desktop.place(new, pane, None, None);
                } else {
                    if let Some(target) = anchor {
                        self.pair_tabs(target, new, split.batch_vertical, cx);
                    }
                    batch = self.desktop.leaf(new).map(|l| l.id);
                }
            }
        }
        if let Some(id) = self.project_id() {
            self.choose(id, cx);
        }
        true
    }
    pub fn open_terminal(&mut self, id: u64, cx: &mut Context<Self>) {
        self.choose(id, cx);
        if self
            .active()
            .and_then(|id| self.tab(id))
            .is_some_and(|t| t.live())
        {
            return;
        }
        let existing = self
            .here()
            .find(|t| t.live())
            .or_else(|| {
                self.tabs
                    .iter()
                    .find(|t| t.parked && t.project == id && t.live())
            })
            .map(|t| t.id);
        if let Some(tab) = existing {
            self.focus_tab(tab, cx);
        } else {
            self.launch_project(cx);
        }
    }
    fn project_action(&mut self, id: u64, action: Action, cx: &mut Context<Self>) {
        if action == Action::Appearance {
            if let Some(menu) = self.menu.as_mut() {
                menu.colors = !menu.colors;
            }
            cx.notify();
            return;
        }
        self.menu = None;
        cx.notify();
        match action {
            Action::Select => return self.select_for_batch(id, cx),
            Action::Batch => return self.launch_selected(cx),
            Action::Rename => return self.rename_node(id, cx),
            _ => {}
        }
        if id == 0 {
            match action {
                Action::Child => self.new_folder(None, cx),
                Action::AddProject => self.new_project(None, cx),
                _ => {}
            }
            return;
        }
        if self.prefs.folder(id).is_some() {
            match action {
                Action::StartFolder => self.start_folder(id, cx),
                Action::StopFolder => {
                    let ids = self.folder_sessions(id);
                    if ids.is_empty() {
                        return;
                    }
                    if self.prefs.appearance.terminal.confirm_tab_close {
                        self.ask(Confirm::StopFolder(id, ids), cx);
                    } else {
                        self.close_tabs(&ids, cx);
                    }
                }
                Action::Child => self.new_folder(Some(id), cx),
                Action::AddProject => self.new_project(Some(id), cx),
                Action::Edit => self.edit_folder(id, cx),
                Action::Remove => self.ask(Confirm::RemoveFolder(id), cx),
                _ => {}
            }
            return;
        }
        let Some(project) = self.prefs.project(id) else {
            return;
        };
        match action {
            Action::External => {
                let path = project.path.clone();
                let open = cx.background_spawn(async move { external_terminal(&path) });
                cx.spawn(async move |this, cx| {
                    if let Err(error) = open.await {
                        let _ = this.update(cx, |ui, cx| {
                            ui.show(
                                format!(
                                    "{}: {error}",
                                    ui.t("外部终端启动失败", "External terminal failed")
                                ),
                                cx,
                            )
                        });
                    }
                })
                .detach();
            }
            Action::AddProject => {
                let path = project.path.clone();
                self.new_project_at(project.parent, Some(path), cx)
            }
            Action::Reveal => cx.open_with_system(&project.path),
            Action::Edit | Action::Group | Action::Clone => self.edit_project(
                id,
                matches!(action, Action::Clone),
                matches!(action, Action::Group),
                cx,
            ),
            Action::Remove => self.ask(Confirm::Remove(id), cx),
            Action::Pin => self.toggle_project_pin(id, cx),
            Action::Providers => self.show_providers(id, cx),
            Action::Extensions => self.open_project_extensions(id, cx),
            Action::Sessions => self.open_sessions(Some(id), cx),
            Action::History => {
                self.navigate(Page::History, cx);
                self.history_filter = Some(id);
            }
            Action::Files => self.open_sidebar_files(id, cx),
            Action::Git => {
                self.preferences.stats_beside_git = false;
                self.prefs.workspace_layout.panel_hidden = false;
                self.prefs.panel = Some(Panel::Git);
                self.choose(id, cx);
            }

            Action::Open => self.open_terminal(id, cx),
            Action::New => {
                self.choose(id, cx);
                self.launch_project(cx);
            }
            Action::Down | Action::Right => {
                if self.layout_locked(cx) {
                    return;
                }
                let anchor = self.current().and_then(|g| g.focus);
                let before = self.tabs.len();
                self.choose(id, cx);
                self.launch_project(cx);
                if let Some(anchor) = anchor {
                    if let Some(tab) = self.tabs.get(before) {
                        self.pair_tabs(anchor, tab.id, matches!(action, Action::Down), cx);
                    } else {
                        self.select_tab(anchor, cx);
                    }
                }
            }
            _ => {}
        }
    }
    pub fn popup(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.reset_input();
        self.menu = Some(Menu {
            quick: None,
            tasks: false,
            target: id,
            layout: None,
            tab: None,
            files: None,
            documents: None,
            position,
            colors: false,
            launch: None,
        });
        cx.notify();
    }

    pub fn launch_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.project_id() else {
            self.new_project(None, cx);
            return;
        };
        self.popup(id, position, cx);
        let tool = self.default_tool();
        if let Some(menu) = &mut self.menu {
            menu.launch = Some(tool);
        }
    }

    pub fn menu_key(&mut self, key: &str, window: &gpui::Window, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|m| m.tasks) {
            if key == "escape" {
                self.menu = None;
                cx.notify();
            }
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.documents.is_some()) {
            self.document_menu_key(key, cx);
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.files.is_some()) {
            self.file_menu_key(key, cx);
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.layout.is_some()) {
            self.layout_key(key, window, cx);
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.tab.is_some()) {
            self.tab_menu_key(key, cx);
            return;
        }
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        match (key, menu.launch) {
            ("escape", _) => self.menu = None,
            ("enter", Some(tool)) => {
                self.menu = None;
                self.launch(tool, false, cx);
            }
            ("up" | "down", Some(tool)) => {
                let options: Vec<_> = self.prefs.enabled_shells().chain(Tool::CLIS).collect();
                let i = options
                    .iter()
                    .position(|&it| it == tool)
                    .unwrap_or_default();
                let step = if key == "up" { options.len() - 1 } else { 1 };
                menu.launch = Some(options[(i + step) % options.len()]);
            }
            _ => return,
        }
        cx.notify();
    }

    fn session_options(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> gpui::Div {
        col().children(
            self.prefs
                .enabled_shells()
                .chain(Tool::CLIS)
                .enumerate()
                .map(|(index, option)| {
                    col()
                        .flex_none()
                        .when(index == 0 || option == Tool::CLIS[0], |el| {
                            el.child(
                                text(if index == 0 { "Shell" } else { "CLI" }, 11., p.muted)
                                    .py(px(5.))
                                    .px(px(8.)),
                            )
                        })
                        .child(
                            row()
                                .id(("session-tool", index))
                                .h(px(30.))
                                .px(px(8.))
                                .gap(px(8.))
                                .cursor_pointer()
                                .rounded_md()
                                .when(tool == option, |r| r.bg(rgb(p.hover)))
                                .hover(move |r| r.bg(rgb(p.active)))
                                .child(crate::editor::tool_icon(option, p))
                                .child(
                                    text(self.prefs.tool_label(option).to_owned(), 13., p.text)
                                        .flex_1()
                                        .truncate(),
                                )
                                .when(self.default_tool() == option, |r| {
                                    r.child(icon(CHECK, 13., p.accent))
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.menu = None;
                                    ui.launch(option, false, cx);
                                })),
                        )
                }),
        )
    }

    fn icon_choices(&self, id: u64, theme: Theme, cx: &Context<Self>) -> gpui::Div {
        let current = self
            .prefs
            .folder(id)
            .and_then(|item| item.icon.as_deref())
            .or_else(|| self.prefs.project(id).and_then(|item| item.icon.as_deref()));
        let choices = crate::artwork::NODE_ICONS
            .iter()
            .map(|entry| Some(entry.0))
            .chain([None]);
        row()
            .flex_wrap()
            .justify_center()
            .gap(px(3.))
            .p(px(4.))
            .bg(rgb(theme.bg))
            .rounded_md()
            .children(choices.enumerate().map(|(index, key)| {
                let label = match key {
                    Some("brand-feishu") => self.t("飞书", "Feishu"),
                    Some("brand-bilibili") => self.t("哔哩哔哩", "Bilibili"),
                    Some("brand-xiaohongshu") => self.t("小红书", "Xiaohongshu"),
                    Some(name) => name,
                    None => self.t("默认图标", "Default icon"),
                };
                row()
                    .id(("node-icon", index))
                    .h(px(26.))
                    .px(px(4.))
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(if current == key {
                        theme.accent
                    } else {
                        theme.bg
                    }))
                    .hover(move |style| style.bg(rgb(theme.hover)))
                    .tooltip(theme.tip(label))
                    .child(if key.is_some() {
                        crate::tree::node_icon(false, None, key, None, theme)
                    } else {
                        text(label, 11., theme.sub)
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(folder) = ui.prefs.folder_mut(id) {
                            folder.icon = key.map(str::to_owned);
                        } else if let Some(project) = ui.prefs.project_mut(id) {
                            project.icon = key.map(str::to_owned);
                        }
                        ui.menu = None;
                        ui.save();
                        cx.notify();
                    }))
            }))
    }

    fn color_choices(
        &self,
        id: u64,
        current: Option<u32>,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let choices = NODE_COLORS.into_iter().map(Some).chain([None]);
        row()
            .flex_wrap()
            .justify_center()
            .gap(px(4.))
            .p(px(5.))
            .bg(rgb(p.bg))
            .rounded_md()
            .children(choices.enumerate().map(|(i, value)| {
                row()
                    .id(("tree-color", i))
                    .h(px(25.))
                    .px(px(6.))
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(if current == value { p.accent } else { p.bg }))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .when_some(value, |e, rgb_value| {
                        e.child(gpui::div().size(px(16.)).rounded_full().bg(rgb(rgb_value)))
                    })
                    .when(value.is_none(), |e| {
                        e.child(text(self.t("恢复默认", "Default"), 11., p.sub))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(folder) = ui.prefs.folder_mut(id) {
                            folder.color = value;
                        } else if let Some(project) = ui.prefs.project_mut(id) {
                            project.color = value;
                        }
                        ui.menu = None;
                        ui.save();
                        cx.notify();
                    }))
            }))
    }

    pub fn context_menu(
        &self,
        menu: &Menu,
        p: Theme,
        height: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = menu.target;
        let folder = self.prefs.folder(id).is_some();
        let pinned = self.prefs.project(id).is_some_and(|p| p.pinned);
        let scope = if folder {
            self.folder_batch_scope(id)
        } else {
            vec![id]
        };
        let selected = !scope.is_empty() && scope.iter().all(|id| self.selected.contains(id));
        let n_live = if folder {
            self.folder_sessions(id).len()
        } else {
            0
        };
        let t = |zh, en| self.t(zh, en);
        let amber = if self.prefs.light { 0xa05e12 } else { 0xf0a239 };
        let violet = if self.prefs.light { 0x7048bf } else { 0xbb93ff };
        let mut items = vec![];
        if folder {
            items.extend([
                (
                    Action::StartFolder,
                    PLAY,
                    t("启动本目录", "Start folder"),
                    p.green,
                ),
                (
                    Action::StopFolder,
                    STOP,
                    t("停止本目录终端", "Stop terminals"),
                    p.red,
                ),
            ]);
        } else {
            items.extend([
                (Action::Open, PLAY, t("打开终端", "Open terminal"), p.green),
                (
                    Action::External,
                    EXTERNAL,
                    t("打开外部终端", "External terminal"),
                    p.sub,
                ),
                (
                    Action::AddProject,
                    ADD,
                    t("新增终端", "Add terminal"),
                    p.blue,
                ),
                (Action::New, TERMINAL, t("新开会话", "New session"), p.sub),
                (Action::Right, SPLIT, t("向右分屏", "Split right"), p.blue),
                (
                    Action::Down,
                    SPLIT_DOWN,
                    t("向下分屏", "Split down"),
                    p.blue,
                ),
                (
                    Action::Clone,
                    COPY,
                    t("克隆项目配置", "Clone project profile"),
                    p.sub,
                ),
            ]);
        }
        items.push((
            Action::Select,
            CHECK,
            if selected {
                t("取消选择", "Deselect")
            } else {
                t("加入已选", "Add to selection")
            },
            p.sub,
        ));
        if !self.selected.is_empty() {
            items.push((
                Action::Batch,
                PLAY,
                t("启动已选", "Launch selected"),
                p.green,
            ));
        }
        if folder {
            items.extend([
                (
                    Action::Child,
                    FOLDER,
                    t("新增子目录", "New subfolder"),
                    p.blue,
                ),
                (
                    Action::AddProject,
                    ADD,
                    t("新增终端", "Add terminal"),
                    p.blue,
                ),
            ]);
        } else {
            items.extend([
                (
                    Action::Reveal,
                    FOLDER,
                    t("打开所在目录", "Open folder"),
                    p.blue,
                ),
                (Action::Files, GRID, t("浏览文件", "Browse files"), p.blue),
                (
                    Action::Sessions,
                    HISTORY,
                    t("会话历史", "Session history"),
                    violet,
                ),
                (
                    Action::Extensions,
                    SLIDERS,
                    t("项目扩展", "Project extensions"),
                    violet,
                ),
                (Action::Git, BRANCH, t("Git 变更", "Git changes"), amber),
                (
                    Action::History,
                    HISTORY,
                    t("启动记录", "Recent launches"),
                    violet,
                ),
                (
                    Action::Pin,
                    PIN,
                    if pinned {
                        t("取消置顶", "Unpin")
                    } else {
                        t("置顶项目", "Pin project")
                    },
                    amber,
                ),
                (
                    Action::Providers,
                    TRANSFER,
                    t("切换供应商", "Switch provider"),
                    violet,
                ),
                (
                    Action::Group,
                    FOLDER,
                    t("移动到目录", "Move to folder"),
                    p.blue,
                ),
            ]);
        }
        items.extend([
            (Action::Rename, PEN, t("重命名", "Rename"), amber),
            (Action::Edit, SLIDERS, t("修改", "Edit"), p.muted),
            (
                Action::Appearance,
                PALETTE,
                t("外观标记", "Appearance"),
                violet,
            ),
            (
                Action::Remove,
                TRASH,
                if folder {
                    t("删除目录", "Delete folder")
                } else {
                    t("移除项目", "Remove project")
                },
                p.red,
            ),
        ]);
        if id == 0 {
            items = vec![
                (Action::Child, FOLDER, t("新建目录", "New folder"), p.blue),
                (
                    Action::AddProject,
                    ADD,
                    t("新增终端", "Add terminal"),
                    p.sub,
                ),
            ];
        }
        let mark = self
            .prefs
            .folder(id)
            .and_then(|f| f.color)
            .or_else(|| self.prefs.project(id).and_then(|p| p.color));
        if menu.launch.is_some() {
            items.clear();
        }
        let entries = items.into_iter().map(|(action, glyph, label, hue)| {
            let disabled = match action {
                Action::StopFolder => n_live == 0,
                Action::StartFolder | Action::Select => scope.is_empty(),
                _ => false,
            };
            let destructive = matches!(action, Action::Remove | Action::StopFolder);
            let separator = matches!(action, Action::Clone | Action::Reveal | Action::Remove)
                || (folder && action == Action::Child)
                || (!folder && action == Action::Rename);
            let caption = match action {
                Action::StopFolder => format!("{label}  ({n_live})"),
                Action::Batch => format!("{label}  ({})", self.selected.len()),
                _ => label.to_owned(),
            };
            col()
                .flex_none()
                .when(separator, |el| {
                    el.child(gpui::div().h(px(1.)).mx(px(7.)).my(px(4.)).bg(rgb(p.line)))
                })
                .child(
                    row()
                        .id(("action", action as usize))
                        .gap(px(9.))
                        .min_h(px(30.))
                        .py(px(4.))
                        .px(px(9.))
                        .rounded_md()
                        .flex_none()
                        .when(disabled, |e| e.opacity(0.46))
                        .when(!disabled, |e| {
                            e.cursor_pointer()
                                .hover(move |style| {
                                    style.bg(rgb(if destructive {
                                        crate::settings::mix(p.panel, p.red, 10)
                                    } else {
                                        p.hover
                                    }))
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.project_action(id, action, cx)
                                }))
                        })
                        .child(p.home(glyph, 14., hue))
                        .child(
                            text(caption, 13., if destructive { p.red } else { p.sub })
                                .flex_1()
                                .truncate(),
                        )
                        .when(action == Action::Appearance, |e| {
                            e.child(icon(if menu.colors { DOWN } else { CHEVRON }, 11., p.muted))
                        }),
                )
                .when(action == Action::Appearance && menu.colors, |e| {
                    e.child(self.color_choices(id, mark, p, cx))
                        .child(self.icon_choices(id, p, cx))
                })
        });
        let list = p
            .floating_menu(("project-menu", id))
            .w(px(if self.lang() == crate::model::Language::English {
                208.
            } else if folder {
                181.
            } else {
                194.
            }))
            .max_h(px(height - 44.))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }))
            .children(entries)
            .when_some(menu.launch, |el, tool| {
                el.child(self.session_options(tool, p, cx))
            });
        deferred(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(7.))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[cfg(windows)]
fn external_terminal(dir: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").ok_or(std::io::ErrorKind::NotFound)?;
    std::process::Command::new(Path::new(&root).join("System32/cmd.exe"))
        .arg("/D")
        .current_dir(dir)
        .creation_flags(0x00000010)
        .spawn()?;
    Ok(())
}
#[cfg(not(windows))]
fn external_terminal(_: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
