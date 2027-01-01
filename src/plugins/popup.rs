//! All transient plugin surfaces live in the owning workspace. No nested event loops.
mod dashboard;
mod live;
mod panel;
mod paths;
mod projects;
use super::services::Control;

use super::services::Effect;
use super::{Item, Panel, Shortcut, Status};
use crate::{settings::Section, style::*, workspace::Workspace};
use gpui::{
    AnyElement, Context, Pixels, Point, ScrollHandle, Size, anchored, deferred, div, prelude::*,
    px, rgb, rgba,
};

enum Pick {
    Command(Shortcut),
    Manage,
    Copy(String),
    Reveal(std::path::PathBuf),
    Choice(String, String),
    Panel(super::services::PanelAction),
    More(Vec<super::services::PanelAction>),
    MenuItem(super::services::PanelAction),
    Field(Control),
    Option {
        id: String,
        value: String,
    },
    Submit {
        id: String,
        paste: bool,
        scope: Option<super::exchange::SyncScope>,
    },
    Close,
    Cancel,
}
struct Row {
    label: String,
    glyph: &'static str,
    pick: Pick,
}

pub(crate) struct Popup {
    owner: (String, String, Status),
    pub(super) singleton: Option<String>,
    project: Option<u64>,
    pub(super) title: String,
    subtitle: String,
    position: Option<Point<Pixels>>,
    rows: Vec<Row>,
    cursor: usize,
    scroll: ScrollHandle,
    panel: Option<panel::Content>,
    dashboard: Option<dashboard::Board>,
    previous: Option<Box<Self>>,
    live: live::State,
    pub(super) keyboard_nav: bool,
    pub(super) pending: bool,
    pub(super) progress: Option<String>,
}

impl Popup {
    fn confirm(
        item: &Item,
        project: Option<u64>,
        title: &str,
        subtitle: String,
        accept: &str,
        glyph: &'static str,
        pick: Pick,
    ) -> Self {
        let mut dialog = Self::new(
            item,
            project,
            title.into(),
            None,
            vec![
                Row {
                    label: String::new(),
                    glyph: "X",
                    pick: Pick::Cancel,
                },
                Row {
                    label: accept.into(),
                    glyph,
                    pick,
                },
            ],
        );
        dialog.subtitle = subtitle;
        dialog
    }
    fn new(
        item: &Item,
        project: Option<u64>,
        title: String,
        position: Option<Point<Pixels>>,
        rows: Vec<Row>,
    ) -> Self {
        Self {
            singleton: None,
            owner: (
                item.manifest.id.clone(),
                item.manifest.version.clone(),
                item.status.clone(),
            ),
            project,
            title,
            subtitle: item.manifest.id.clone(),
            position,
            rows,
            cursor: 0,
            scroll: ScrollHandle::default(),
            panel: None,
            dashboard: None,
            previous: None,
            live: Default::default(),
            keyboard_nav: false,
            pending: false,
            progress: None,
        }
    }
    pub(super) fn reuses(&self, item: &Item, project: Option<u64>, key: &str) -> bool {
        self.matches(item)
            && item.active()
            && self.project == project
            && self.singleton.as_deref() == Some(key)
    }
    fn matches(&self, i: &Item) -> bool {
        i.manifest.id == self.owner.0
            && i.manifest.version == self.owner.1
            && i.status == self.owner.2
    }
    pub(super) fn resume_refresh(&mut self, old: Self) {
        if self.owner != old.owner || self.project != old.project {
            return;
        }
        self.singleton = old.singleton.clone();
        self.keyboard_nav = old.keyboard_nav;
        if (self.dashboard.is_none() && self.title != old.title)
            || self.dashboard.is_some() != old.dashboard.is_some()
        {
            return;
        }
        let same_action = |a: &super::services::PanelAction, b: &super::services::PanelAction| {
            a.id == b.id && a.label == b.label && a.confirm == b.confirm && a.paste == b.paste
        };
        let same = |at: usize, r: &Row| match (&old.rows[at].pick, &r.pick) {
            (Pick::Close, Pick::Close) => true,
            (Pick::Panel(a), Pick::Panel(b)) => same_action(a, b),
            (Pick::More(a), Pick::More(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_action(a, b))
            }
            (
                Pick::Field(Control::Choice { id: a, .. }),
                Pick::Field(Control::Choice { id: b, .. }),
            )
            | (
                Pick::Field(Control::Path { id: a, .. }),
                Pick::Field(Control::Path { id: b, .. }),
            )
            | (
                Pick::Field(Control::Input { id: a, .. }),
                Pick::Field(Control::Input { id: b, .. }),
            )
            | (
                Pick::Field(Control::Toggle { id: a, .. }),
                Pick::Field(Control::Toggle { id: b, .. }),
            ) => a == b,
            _ => false,
        };
        if self.dashboard.is_some() {
            // Card indices are not direct children of the scroll viewport.
            // Preserve its pixel offset even when a live session disappears.
            self.scroll = old.scroll.clone();
        }
        let find = |at: usize| self.rows.iter().position(|r| same(at, r));
        let record = |p: &Self, at: usize| {
            let (name, value) = p.dashboard.as_ref()?.record(p.rows[at].item()?)?;
            Some((name.to_owned(), value.to_owned()))
        };
        // 记录换了位置时宁可让用户再点一次，也不能对另一条记录执行。
        self.live.next = old
            .live
            .next
            .and_then(|at| Some((at, find(at)?)))
            .filter(|&(was, now)| record(&old, was) == record(self, now))
            .map(|(_, now)| now);
        // 提交上一项期间用户可能已在下一项里输入，刷新不能丢掉。
        let editor = old
            .live
            .editor
            .as_ref()
            .and_then(|(at, line)| Some((find(*at)?, line.clone())));
        let cursor = find(old.cursor);
        self.live.editor = editor;
        if let Some(cursor) = cursor {
            self.cursor = cursor;
            self.scroll = old.scroll;
            if matches!(self.rows[cursor].pick, Pick::Field(Control::Path { .. })) {
                self.reveal_cursor();
            }
            if cursor != old.cursor && self.dashboard.is_none() {
                self.scroll.scroll_to_item(cursor);
            }
        } else {
            // Never move Enter onto a newly arrived approval.
            self.cursor = self.rows.len() - 1;
        }
    }

    fn select(&mut self, n: usize, reverse: bool) {
        if n < self.rows.len() && self.cursor != n {
            self.cursor = n;
            self.skip_headers(reverse);
            self.reveal_cursor();
        }
    }

    fn reveal_cursor(&self) {
        if let Some(board) = &self.dashboard {
            board.reveal(self.cursor)
        } else if self.previous.is_none() {
            self.scroll.scroll_to_item(self.cursor)
        }
    }
}

impl Panel {
    // File dialogs and Alt+Tab both deactivate the owner. Keep the same
    // panel (including a pending reply, editor or nested consent dialog).
    pub(crate) fn window_deactivated(&mut self) -> bool {
        if let Some(p) = &mut self.popup
            && (p.panel.is_some() || p.previous.as_ref().is_some_and(|old| old.panel.is_some()))
        {
            return p.dismiss_dropdown();
        }
        self.surface_epoch += 1;
        self.popup.take().is_some()
    }

    pub(super) fn check_popup(&mut self) {
        if self
            .popup
            .as_ref()
            .is_some_and(|p| !self.items.iter().any(|i| p.matches(i)))
        {
            self.popup = None;
        }
        if let Some(op) = &mut self.component_op
            && op
                .hidden_popup
                .as_ref()
                .is_some_and(|p| !self.items.iter().any(|i| p.matches(i)))
        {
            op.hidden_popup = None;
        }
    }
}

impl Workspace {
    pub(crate) fn plugin_terminals(&self, project: u64) -> Vec<Shortcut> {
        if !self.workspace_writable()
            || !self
                .project()
                .is_some_and(|p| p.id == project && p.ssh.is_none())
        {
            return Vec::new();
        }
        let mut commands = Vec::new();
        for item in self
            .plugins
            .items
            .iter()
            .filter(|i| i.enabled && matches!(i.status, Status::Running(_)))
        {
            for command in &item.manifest.contributes.commands {
                if command.confirm && command.terminal() {
                    commands.push(item.shortcut(command, self.lang()));
                }
            }
        }
        commands
    }

    pub(crate) fn plugin_choices(
        &mut self,
        id: &str,
        key: &str,
        choices: Vec<(String, String)>,
        selected: &str,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if choices.is_empty()
            || self.plugins.busy
            || self.plugins.preview.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        let Some(item) =
            self.plugins.items.iter().find(|i| {
                i.manifest.id == id && i.enabled && !matches!(i.status, Status::Blocked(_))
            })
        else {
            return;
        };
        let m = &item.manifest;
        let Some(setting) = m.contributes.settings.iter().find(|s| s.key == key) else {
            return;
        };
        let title = m.localized(self.lang(), &format!("setting.{key}"), &setting.title);
        let current = choices.iter().position(|(v, _)| v == selected).unwrap_or(0);
        let rows = choices
            .into_iter()
            .map(|(value, label)| Row {
                label,
                glyph: if value == selected { "Check" } else { "" },
                pick: Pick::Choice(key.into(), value),
            })
            .collect();
        let mut menu = Popup::new(item, self.project_id(), title.into(), Some(position), rows);
        menu.select(current, false);
        self.plugins.popup = Some(menu);
        cx.notify();
    }

    pub(crate) fn open_plugin_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.plugin_menu(id, at, false, cx);
    }

    pub(crate) fn plugin_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        terminals: bool,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.busy
            || self.plugins.preview.is_some()
            || self.confirm.is_some()
            || self.plugins.confirm.is_some()
            || self.commands.is_some()
            || self.editor.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        let Some(item) = self.plugins.items.iter().find(|i| {
            i.manifest.id == id
                && (i.active()
                    || (!terminals
                        && (i.has_shortcuts("plugin-menu") || i.has_shortcuts("statusBar"))))
        }) else {
            return;
        };
        let mut rows = Vec::new();
        let entries = if terminals {
            item.manifest
                .contributes
                .commands
                .iter()
                .filter(|c| c.terminal())
                .map(|c| item.shortcut(c, self.lang()))
                .collect()
        } else {
            item.shortcuts_at("plugin-menu", self.lang())
        };
        for cmd in entries {
            rows.push(Row {
                label: cmd.title.clone(),
                glyph: if terminals { TERMINAL } else { cmd.glyph },
                pick: Pick::Command(cmd),
            });
        }
        if !terminals {
            rows.push(Row {
                label: self.t("管理插件", "Manage plugin").into(),
                glyph: GEAR,
                pick: Pick::Manage,
            });
        } else if rows.is_empty() {
            return;
        }
        self.menu = None;
        self.market.focused = false;
        self.plugins.popup = Some(Popup::new(
            item,
            self.project_id(),
            item.manifest.display_name(self.lang()).into(),
            Some(at),
            rows,
        ));
        cx.notify();
    }

    pub(super) fn confirm_plugin_command(
        &mut self,
        cmd: &Shortcut,
        cx: &mut Context<Self>,
    ) -> bool {
        if cmd.confirmed {
            return false;
        }
        let Some(item) = self.plugins.items.iter().find(|i| i.accepts(cmd)) else {
            return false;
        };
        let Some(c) = item
            .manifest
            .contributes
            .commands
            .iter()
            .find(|c| c.id == cmd.command && c.confirm)
        else {
            return false;
        };
        let mut action = cmd.clone();
        action.title = item.shortcut(c, self.lang()).title;
        action.confirmed = true;
        let terminal = c.terminal();
        let subtitle = if terminal {
            if !self.project().is_some_and(|p| p.ssh.is_none()) || self.tabs.len() >= 32 {
                self.show(
                    self.t(
                        "请选择本地项目并确保有空余标签（最多 32 个）",
                        "Select a local project with a free tab slot (32 max)",
                    ),
                    cx,
                );
                return true;
            }
            let scope = self.t(
                "此标签的输入和粘贴内容将发给插件，不共享其他终端。",
                "Typed and pasted text in this tab goes to the plugin. Other tabs are not shared.",
            );
            format!(
                "{} · {}\n{}\n{}",
                action.name,
                action.title,
                scope,
                self.project().map_or("", |p| p.name.as_str()),
            )
        } else {
            format!("{} · {}", action.name, action.title)
        };
        self.plugins.popup = Some(Popup::confirm(
            item,
            self.project_id(),
            if terminal {
                self.t("打开插件终端？", "Open plugin terminal?")
            } else {
                self.t("执行插件命令？", "Run plugin command?")
            },
            subtitle,
            if terminal {
                self.t("允许并打开", "Allow and open")
            } else {
                self.t("确认执行", "Run command")
            },
            PLAY,
            Pick::Command(action),
        ));
        cx.notify();
        true
    }

    pub(super) fn plugin_effect(
        &mut self,
        id: &str,
        version: &str,
        effect: Effect,
        singleton: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Effect::Message(message) = effect {
            self.show(message, cx);
            return;
        }
        if self.plugins.popup.is_some()
            || self.plugins.confirm.is_some()
            || self.plugins.preview.is_some()
            || self.confirm.is_some()
            || self.commands.is_some()
            || self.editor.is_some()
            || self.menu.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        let Some(item) = self
            .plugins
            .items
            .iter()
            .find(|it| it.manifest.id == id && it.manifest.version == version && it.active())
        else {
            return;
        };
        let name = item.manifest.display_name(self.lang());
        match effect {
            Effect::Message(_) => unreachable!(),
            Effect::Terminal(stream) => self.open_plugin_terminal(id, stream, cx),
            Effect::Panel(spec) => {
                self.plugins.popup =
                    Popup::panel(item, self.project_id(), spec, self.t("关闭", "Close"));
                if self.plugins.popup.is_none() {
                    self.show(self.t("无法生成二维码", "Could not encode QR code"), cx);
                } else {
                    if let Some(popup) = self.plugins.popup.as_mut() {
                        popup.singleton = singleton;
                    }
                    self.start_panel_timer(cx);
                }
            }
            Effect::Settings => self.manage_plugin(id, cx),
            Effect::Menu => {
                self.open_plugin_menu(id, gpui::point(px(0.), px(0.)), cx);
                if let Some(menu) = &mut self.plugins.popup {
                    menu.position = None;
                }
            }
            Effect::Storage(path) => {
                self.plugins.popup = Some(Popup::confirm(
                    item,
                    self.project_id(),
                    self.t("显示插件数据目录？", "Reveal plugin data folder?"),
                    format!("{name} · v{}", item.manifest.version),
                    self.t("在文件管理器中显示", "Reveal in file manager"),
                    FOLDER,
                    Pick::Reveal(path),
                ));
            }
            Effect::Copy(value) => {
                self.plugins.popup = Some(Popup::confirm(
                    item,
                    self.project_id(),
                    self.t("替换剪贴板内容？", "Replace clipboard contents?"),
                    format!("{name} · v{}", item.manifest.version),
                    self.t("复制", "Copy"),
                    "Copy",
                    Pick::Copy(value),
                ));
            }
        }
        cx.notify();
    }

    fn manage_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        self.section = Section::Plugins;
        if !self.on_plugin_page() {
            self.open_settings(cx);
        }
        self.market.open_installed();
        self.market.select(id);
    }

    pub(crate) fn plugin_popup_key(&mut self, key: &str, held: bool, cx: &mut Context<Self>) {
        let busy_component = self.plugins.component_op.is_some();
        let Some(p) = &mut self.plugins.popup else {
            return;
        };
        if p.live.picking
            || ((p.live.busy || p.progress.is_some() || busy_component) && key != "escape")
        {
            return;
        }
        if matches!(
            key,
            "up" | "down" | "left" | "right" | "tab" | "home" | "end"
        ) {
            p.keyboard_nav = true;
        }
        if key == "escape" && !p.is_project_picker() && p.collapse_fields() {
            self.preedit.clear();
            cx.notify();
            return;
        }
        if p.navigate_more(key) {
            cx.notify();
            return;
        }
        let n = p.rows.len();
        let consent = p
            .previous
            .as_ref()
            .is_some_and(|prev| prev.dashboard.is_some());
        match key {
            "tab" | "left" | "right" if consent => p.select((p.cursor + 1) % n, false),
            "tab" if p.panel.is_some() => {
                if p.live.editor.is_some() {
                    self.leave_live_input(cx);
                    return;
                }
                p.select((p.cursor + 1) % n, false);
            }
            "left" | "right" if p.dashboard.is_some() => p.switch_column(key == "right"),
            "escape" | "tab" => {
                if let Some(prev) = p.previous.take() {
                    self.plugins.popup = Some(*prev);
                    self.start_panel_timer(cx);
                    self.preedit.clear();
                } else {
                    self.close_plugin_popup(cx);
                    return;
                }
            }
            "down" => p.select((p.cursor + 1) % n, false),
            "up" => p.select((p.cursor + n - 1) % n, true),
            "home" => p.select(0, false),
            "end" => p.select(n - 1, true),
            "enter" | "space" if !held => {
                let i = p.cursor;
                self.pick_plugin_row(i, cx);
            }
            _ => return,
        }
        cx.notify();
    }
    pub(super) fn click_plugin_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.plugins.popup {
            p.keyboard_nav = false;
        }
        self.pick_plugin_row(index, cx);
    }
    fn pick_plugin_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.plugins.check_popup();
        if self.plugins.popup.as_ref().is_some_and(|p| p.live.picking) {
            return;
        }
        if self.plugins.busy || self.plugins.popup.as_ref().is_some_and(|p| p.live.busy) {
            if self
                .plugins
                .popup
                .as_ref()
                .and_then(|p| p.rows.get(index))
                .is_some_and(|r| matches!(r.pick, Pick::Close))
            {
                self.close_plugin_popup(cx);
            } else {
                self.open_input_while_busy(index, cx);
            }
            return;
        }
        if index == 1
            && let Some(d) = self.plugins.popup.as_ref()
            && !d.can_submit_projects()
        {
            return;
        }
        let Some(mut popup) = self.plugins.popup.take() else {
            return;
        };
        cx.notify();
        if popup.project != self.project_id() {
            self.show(
                self.t(
                    "项目已切换，请重新操作",
                    "Project changed. Reopen the action.",
                ),
                cx,
            );
            return;
        }
        if self.plugins.busy
            || self.confirm.is_some()
            || self.plugins.preview.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        if index >= popup.rows.len() {
            return;
        }
        if popup.unsent_draft(index).is_some() {
            self.send_draft_then(popup, index, cx);
            return;
        }
        if popup.dashboard.is_some() {
            let owner = popup.owner.clone();
            match &popup.rows[index].pick {
                Pick::More(_) => {
                    popup.toggle_more(index);
                    self.preedit.clear();
                    self.plugins.popup = Some(popup);
                    return;
                }
                Pick::Panel(action) | Pick::MenuItem(action) => {
                    let action = action.clone();
                    self.preedit.clear();
                    popup.collapse_fields();
                    if action.confirm || action.paste {
                        self.pick_panel_action(owner, action, Some(&popup.live), cx);
                        if let Some(dialog) = &mut self.plugins.popup {
                            dialog.previous = Some(Box::new(popup));
                        } else {
                            self.plugins.popup = Some(popup);
                        }
                    } else {
                        self.plugins.popup = Some(popup);
                        self.pick_panel_action(owner, action, None, cx);
                    }
                    return;
                }
                Pick::Option { id, value } => {
                    let (id, value) = (id.clone(), value.clone());
                    popup.collapse_fields();
                    self.plugins.popup = Some(popup);
                    self.invoke_panel_action(owner.0, owner.1, id, Some(value), cx);
                    return;
                }
                _ => {}
            }
        }
        if matches!(popup.rows[index].pick, Pick::Field(_)) {
            self.pick_live_control(popup, index, cx);
            return;
        }
        self.preedit.clear();
        let row = popup.rows.remove(index);
        match row.pick {
            Pick::Choice(key, value) => self.plugin_action(
                super::Action::SetField(popup.owner.0, key, value.into()),
                cx,
            ),
            Pick::Field(_) | Pick::More(_) | Pick::MenuItem(_) => unreachable!(),
            Pick::Option { id, value: text } => {
                if let Some(mut previous) = popup.previous.take() {
                    previous.collapse_fields();
                    self.plugins.popup = Some(*previous);
                }
                self.invoke_panel_action(popup.owner.0, popup.owner.1, id, Some(text), cx)
            }
            Pick::Cancel | Pick::Close => {
                if let Some(prev) = popup.previous.take() {
                    self.plugins.popup = Some(*prev);
                    self.start_panel_timer(cx);
                } else {
                    self.plugins.popup = Some(popup);
                    self.close_plugin_popup(cx);
                }
            }
            Pick::Panel(action) => self.pick_panel_action(popup.owner, action, None, cx),
            Pick::Submit { id, paste, scope } => {
                self.plugins.popup = popup.previous.take().map(|p| *p);
                self.start_panel_timer(cx);
                // Compare the same projection immediately before dispatch; both
                // captures happen on the same UI turn, without an await.
                if scope
                    .as_ref()
                    .is_some_and(|s| !s.matches(&self.prefs, self.project_id(), &id))
                {
                    self.show(
                        self.t(
                            "项目目录已变更，请重新确认",
                            "Projects changed. Confirm again.",
                        ),
                        cx,
                    );
                    return;
                }
                if let Some(scope) = scope {
                    let exchange =
                        super::exchange::Exchange::approved_projects(scope.into_projects());
                    self.invoke_selection(popup.owner, id, exchange, cx);
                    return;
                }
                self.submit_panel_action(popup.owner, id, paste, cx)
            }
            Pick::Command(cmd) => self.invoke_plugin(cmd, cx),
            Pick::Manage => self.manage_plugin(&popup.owner.0, cx),
            Pick::Copy(value) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(value));
                self.show(self.t("已复制", "Copied"), cx);
            }
            Pick::Reveal(path) => cx.reveal_path(&path),
        }
    }

    pub(crate) fn plugin_popup(
        &self,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.plugins.popup.as_ref()?;
        if let Some(board) = &model.dashboard {
            return Some(self.plugin_dashboard(model, board, None, p, size, cx));
        }
        if let Some(previous) = model.previous.as_deref()
            && let Some(board) = &previous.dashboard
        {
            return Some(self.plugin_dashboard(previous, board, Some(model), p, size, cx));
        }
        let dialog = model.position.is_none();
        let panel = model.panel.is_some();
        let width = if model.panel.is_some()
            || model.rows.iter().any(|r| {
                matches!(&r.pick, Pick::Submit { .. })
                    || matches!(&r.pick, Pick::Command(c) if c.confirmed)
            }) {
            560.
        } else if dialog {
            380.
        } else {
            274.
        };
        let copy = model.rows.iter().find_map(|row| {
            if let Pick::Copy(value) = &row.pick {
                Some(value.clone())
            } else {
                None
            }
        });
        let menu = p
            .floating_menu("plugin-popup")
            .w((size.width - px(20.)).min(px(width)))
            .max_h(size.height - px(20.))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                if let Some(p) = &mut ui.plugins.popup
                    && p.panel.is_some()
                {
                    if p.dismiss_dropdown() {
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                ui.preedit.clear();
                ui.plugins.popup = ui
                    .plugins
                    .popup
                    .take()
                    .and_then(|p| p.previous.map(|prev| *prev));
                ui.start_panel_timer(cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                col()
                    .px(px(10.))
                    .py(px(7.))
                    .gap(px(3.))
                    .flex_none()
                    .when(panel, |d| d.pt(px(10.)))
                    .child(
                        text(
                            model.progress.as_deref().unwrap_or(&model.title),
                            if panel { 16. } else { 13. },
                            p.text,
                        )
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate(),
                    )
                    .when(model.subtitle != model.owner.0, |header| {
                        header.child(
                            if model
                                .rows
                                .iter()
                                .any(|r| matches!(r.pick, Pick::Submit { .. }))
                            {
                                div()
                                    .id("plugin-confirm-details")
                                    .max_h((size.height - px(175.)).max(px(40.)))
                                    .overflow_y_scroll()
                                    .child(
                                        text(&model.subtitle, 13., p.text)
                                            .line_height(px(21.))
                                            .whitespace_normal(),
                                    )
                                    .into_any_element()
                            } else {
                                text(&model.subtitle, 11.5, p.sub)
                                    .line_clamp(if dialog { 4 } else { 1 })
                                    .into_any_element()
                            },
                        )
                    })
                    .id("plugin-popup-heading")
                    .tooltip(p.tip(model.owner.0.clone())),
            )
            .when_some(model.panel.as_ref(), |menu, panel| {
                menu.child(panel.view(p, model.live.remaining(), self.t("已过期", "Expired"), size))
            })
            .when_some(copy, |d, value| {
                d.child(
                    col()
                        .id("plugin-copy-preview")
                        .max_h(px(106.))
                        .overflow_y_scroll()
                        .m(px(6.))
                        .rounded(px(6.))
                        .p(px(8.))
                        .bg(rgb(p.panel))
                        .child(text(value, 13., p.text).whitespace_normal()),
                )
            })
            .child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.menu_separator()))
            .child(
                col()
                    .id("plugin-popup-list")
                    .min_h_0()
                    .max_h((size.height - px(126.)).min(px(410.)))
                    .track_scroll(&model.scroll)
                    .overflow_y_scroll()
                    .children(model.rows.iter().enumerate().map(|(i, r)| {
                        let current = model.keyboard_nav && i == model.cursor;
                        if let Pick::Field(control) = &r.pick {
                            return self.live_field(model, i, control, p, cx).into_any_element();
                        }
                        let label = if matches!(r.pick, Pick::Cancel) {
                            self.t("取消", "Cancel").to_owned()
                        } else {
                            r.label.clone()
                        };
                        row()
                            .id(("plugin-choice", i))
                            .flex_none()
                            .h(px(if panel && model.live.has_fields {
                                34.
                            } else if panel {
                                39.
                            } else {
                                32.
                            }))
                            .when(matches!(r.pick, Pick::Option { .. }), |d| {
                                d.pl(px(34.)).bg(rgb(p.panel))
                            })
                            .when(panel, |d| d.mx(px(6.)).my(px(1.)))
                            .when(panel && matches!(r.pick, Pick::Close), |d| {
                                d.mt(px(6.)).justify_center()
                            })
                            .rounded(px(6.))
                            .px(px(9.))
                            .gap(px(8.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .when(current, |d| d.bg(rgb(p.active)))
                            .when_else(
                                r.glyph.is_empty(),
                                |row| row.child(div().size(px(15.)).flex_none()),
                                |row| row.child(p.home(r.glyph, 15., p.sub)),
                            )
                            .child(
                                text(
                                    &label,
                                    if panel { 13. } else { 12.5 },
                                    if current {
                                        p.accent
                                    } else if matches!(r.pick, Pick::Close) {
                                        p.sub
                                    } else {
                                        p.text
                                    },
                                )
                                .min_w_0()
                                .truncate(),
                            )
                            .when(matches!(r.pick, Pick::Panel(_)), |d| {
                                d.child(row().flex_1()).child(icon(CHEVRON, 14., p.muted))
                            })
                            .tooltip(p.tip(label))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.click_plugin_row(i, cx);
                            }))
                            .into_any_element()
                    })),
            );
        let backdrop = div().absolute().inset_0().occlude();
        let layer = if let Some(at) = model.position {
            backdrop.child(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
        } else {
            backdrop
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000060))
                .child(menu)
        };
        Some(deferred(layer).with_priority(4).into_any_element())
    }
}
