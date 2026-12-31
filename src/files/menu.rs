use super::*;
use crate::plugins::Shortcut;
use crate::style::{CODE, COPY, FILE, PASTE, PEN, TRASH};
use gpui::{Keystroke, Pixels, Point, ScrollHandle, Size, anchored, deferred, div};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    File,
    Folder,
    Paste,
    Ignore,
    Diff,
    Rename,
    Copy,
    Cut,
    Trash,
    Reveal,
    Open,
    Absolute,
    Formats,
    Ai,
    Relative,
    Tree,
}

pub(crate) struct FileMenu {
    pub(super) target: Selection,
    pub(super) path: PathBuf,
    pub(super) folder: bool,
    formats: bool,
    cursor: Option<usize>,
    scroll: ScrollHandle,
}

#[derive(Clone, PartialEq)]
enum MenuAction {
    Builtin(Command),
    Plugin(Shortcut),
}

struct Item {
    action: MenuAction,
    label: String,
    glyph: &'static str,
    separator: bool,
    enabled: bool,
}

impl Workspace {
    pub(super) fn open_file_menu(
        &mut self,
        path: Option<PathBuf>,
        folder: bool,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.in_files() || self.files.writing {
            return;
        }
        if path.as_ref().is_none_or(|p| !self.files.marked.contains(p)) {
            self.files.marked.clear();
        }
        self.files.selected = path;
        let Some(menu) = self.file_target(folder) else {
            return;
        };
        self.popup(0, at, cx);
        self.files.focused = true;
        if let Some(m) = &mut self.menu {
            m.files = Some(menu);
        }
    }

    fn file_target(&self, folder: bool) -> Option<FileMenu> {
        let (project, root) = self.work_scope()?;
        Some(FileMenu {
            target: Selection {
                project,
                root,
                paths: self.files.selected_paths(),
            },
            path: self.files.selected.clone().unwrap_or_default(),
            folder,
            formats: false,
            cursor: None,
            scroll: ScrollHandle::new(),
        })
    }

    pub(super) fn tree_command_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = key.modifiers;
        if m.alt || m.shift {
            return false;
        }
        let cmd = match (m.control, key.key.as_str()) {
            (true, "a") => {
                self.files.marked = self.files.tree.iter().map(|e| e.relative.clone()).collect();
                self.files.selected = self.files.marked.first().cloned();
                return true;
            }
            (true, "c") => Command::Copy,
            (true, "x") => Command::Cut,
            (true, "v") => Command::Paste,
            (false, "delete") => Command::Trash,
            (true, "backspace") if cfg!(target_os = "macos") => Command::Trash,
            _ => return false,
        };
        let folder = match self.files.selected.as_ref() {
            Some(p) => match self.files.tree.iter().find(|e| e.relative == *p) {
                Some(e) => e.folder,
                None => return true,
            },
            None if cmd == Command::Paste => true,
            None => return true,
        };
        if let Some(menu) = self.file_target(folder) {
            self.run_file_command(menu, cmd, cx);
        }
        true
    }

    fn file_items(&self, menu: &FileMenu) -> Vec<Item> {
        use Command::*;
        let mut items = Vec::new();
        let mut add = |command, label: String, glyph, separator, enabled| {
            items.push(Item {
                action: MenuAction::Builtin(command),
                label,
                glyph,
                separator,
                enabled,
            })
        };
        if menu.formats {
            add(
                Ai,
                self.t("复制 AI 路径", "Copy AI path").into(),
                "Sparkles",
                false,
                true,
            );
            add(
                Relative,
                self.t("复制相对路径", "Copy relative path").into(),
                "Link2",
                false,
                true,
            );
            return items;
        }
        let root = menu.path.as_os_str().is_empty();
        let count = menu.target.paths.len();
        let ready = self.files.pending.is_none();
        // External files and screenshots need no prior internal selection.
        let paste = ready;
        if menu.folder {
            add(
                File,
                self.t("新建文件", "New file").into(),
                FILE,
                false,
                ready,
            );
            add(
                Folder,
                self.t("新建文件夹", "New folder").into(),
                controls::NEW_FOLDER,
                false,
                ready,
            );
            add(Paste, self.t("粘贴", "Paste").into(), PASTE, false, paste);
            if !root {
                let ignored = self
                    .prefs
                    .file_ignored
                    .is_manual(menu.target.project, &menu.path);
                add(
                    Ignore,
                    if ignored {
                        self.t("取消忽略", "Unignore")
                    } else {
                        self.t("忽略", "Ignore")
                    }
                    .into(),
                    "EyeOff",
                    false,
                    ready,
                );
            }
        }
        if !root {
            if !menu.folder && self.git.can_diff(&menu.target.root, &menu.path) {
                add(
                    Diff,
                    self.t("查看 Diff", "View diff").into(),
                    CODE,
                    false,
                    true,
                );
            }
            add(
                Rename,
                self.t("重命名", "Rename").into(),
                PEN,
                menu.folder,
                count == 1 && self.files.marked.len() <= 1 && ready,
            );
            for (cmd, zh, en, glyph) in [
                (Copy, "复制选中项", "Copy selected", COPY),
                (Cut, "剪切选中项", "Cut selected", "Scissors"),
                (Trash, "删除选中项", "Delete selected", TRASH),
            ] {
                add(
                    cmd,
                    if matches!(self.lang(), crate::model::Language::Chinese) {
                        format!("{zh}（{count}）")
                    } else {
                        format!("{en} ({count})")
                    },
                    glyph,
                    false,
                    cmd != Trash || (self.files_trashable() && ready),
                );
            }
            if !menu.folder {
                add(Paste, self.t("粘贴", "Paste").into(), PASTE, false, paste);
            }
        }
        add(
            Reveal,
            self.t("打开所在文件夹", "Open containing folder").into(),
            "FolderOpen",
            root,
            true,
        );
        if !root
            && !menu.folder
            && let Some((zh, en)) = external_open_label(&menu.path)
        {
            add(Open, self.t(zh, en).into(), FILE, true, ready && count == 1);
        }
        add(
            Absolute,
            self.t("复制路径", "Copy path").into(),
            COPY,
            !root,
            true,
        );
        add(
            Formats,
            self.t("复制路径为", "Copy path as").into(),
            COPY,
            false,
            true,
        );
        if menu.folder {
            add(
                Tree,
                self.t("复制 AI 树", "Copy AI tree").into(),
                FOLDER,
                false,
                true,
            );
        }
        // 剩下的入口都要在本机打开文件，插件收到的也是本机路径。
        if is_remote(&menu.target.root) {
            let (writable, trash) = (self.files_writable(), self.files_trashable());
            items.retain(|item| match item.action {
                MenuAction::Builtin(cmd) => {
                    !commands::local_only(cmd)
                        && (writable || !matches!(cmd, File | Folder | Rename))
                        && (trash || cmd != Trash)
                }
                MenuAction::Plugin(_) => false,
            });
            return items;
        }
        for (i, shortcut) in self
            .plugins
            .commands_at("file.context", self.lang())
            .into_iter()
            .enumerate()
        {
            items.push(Item {
                label: shortcut.title.clone(),
                glyph: shortcut.glyph,
                action: MenuAction::Plugin(shortcut),
                separator: i == 0,
                enabled: self.workspace_writable()
                    && !self.plugins.busy
                    && self.plugins.preview.is_none(),
            });
        }
        items
    }

    fn file_menu_action(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        if action == MenuAction::Builtin(Command::Formats) {
            if let Some(m) = self.menu.as_mut().and_then(|m| m.files.as_mut()) {
                m.formats = true;
                m.cursor = Some(0);
                m.scroll = ScrollHandle::new();
            }
            cx.notify();
        } else if let Some(menu) = self.menu.take().and_then(|m| m.files) {
            match action {
                MenuAction::Builtin(cmd) => self.run_file_command(menu, cmd, cx),
                MenuAction::Plugin(shortcut) => {
                    if !menu.formats
                        && menu.target.current(self)
                        && !self.files.writing
                        && self
                            .plugins
                            .commands_at("file.context", self.lang())
                            .contains(&shortcut)
                    {
                        self.invoke_plugin(shortcut, cx);
                    }
                }
            }
            cx.notify();
        }
    }

    pub(crate) fn file_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref().and_then(|m| m.files.as_ref()) else {
            return;
        };
        let items = self.file_items(menu);
        let n = items.len();
        let current = menu.cursor.and_then(|i| items.get(i));
        match key {
            "left" | "escape" if menu.formats => {
                if let Some(m) = self.menu.as_mut().and_then(|m| m.files.as_mut()) {
                    m.formats = false;
                    m.cursor = None;
                }
            }
            "escape" => self.menu = None,
            "enter" | "right" => {
                if let Some(item) = current
                    && item.enabled
                    && (key == "enter" || item.action == MenuAction::Builtin(Command::Formats))
                {
                    self.file_menu_action(item.action.clone(), cx);
                }
            }
            "up" | "down" => {
                let step = if key == "up" { n - 1 } else { 1 };
                let start = menu.cursor.unwrap_or(if key == "up" { 0 } else { n - 1 });
                if let Some(next) = (1..=n)
                    .map(|i| (start + i * step) % n)
                    .find(|&i| items[i].enabled)
                    && let Some(m) = self.menu.as_mut().and_then(|m| m.files.as_mut())
                {
                    m.cursor = Some(next);
                    m.scroll.scroll_to_item(next);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn file_menu(
        &self,
        menu: &FileMenu,
        at: Point<Pixels>,
        p: Theme,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let items = self.file_items(menu);
        let list = p
            .floating_menu("file-context")
            .w(px(
                if items
                    .iter()
                    .any(|i| matches!(i.action, MenuAction::Plugin(_)))
                {
                    238.
                } else if matches!(self.lang(), crate::model::Language::Chinese) {
                    168.
                } else {
                    218.
                },
            ))
            .max_h(viewport.height - px(18.))
            .track_scroll(&menu.scroll)
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                if ui.menu.as_ref().is_some_and(|m| m.files.is_some()) {
                    ui.menu = None;
                    cx.notify();
                }
            }))
            .children(items.into_iter().enumerate().map(|(i, item)| {
                let action = item.action;
                let danger = action == MenuAction::Builtin(Command::Trash);
                let formats = action == MenuAction::Builtin(Command::Formats);
                let plugin = match &action {
                    MenuAction::Plugin(s) => Some((
                        s.name.clone(),
                        format!("{} · {}\n{}", s.name, s.plugin, s.title),
                    )),
                    _ => None,
                };
                let ink = if danger { p.red } else { p.sub };
                let glyph = if plugin.is_some() {
                    p.home(item.glyph, 14., ink)
                } else {
                    icon(item.glyph, 14., ink)
                };
                col()
                    .flex_none()
                    .when(item.separator, |r| {
                        r.child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.menu_separator()))
                    })
                    .child(
                        row()
                            .id(("file-command", i))
                            .h(px(26.))
                            .rounded(px(6.))
                            .px(px(8.))
                            .gap(px(8.))
                            .text_color(rgb(ink))
                            .when(!item.enabled, |r| r.opacity(0.43))
                            .when(menu.cursor == Some(i), |r| {
                                r.bg(rgb(p.active)).text_color(rgb(if danger {
                                    p.red
                                } else {
                                    p.text
                                }))
                            })
                            .when(item.enabled, |r| {
                                r.cursor_pointer()
                                    .hover(move |r| {
                                        r.bg(rgb(p.hover)).text_color(rgb(if danger {
                                            p.red
                                        } else {
                                            p.text
                                        }))
                                    })
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.file_menu_action(action.clone(), cx)
                                    }))
                            })
                            .child(glyph.when(!danger, |g| g.opacity(0.75)))
                            .child(
                                div()
                                    .text_size(gpui::rems(12. / 16.))
                                    .line_height(gpui::rems(1.))
                                    .flex_1()
                                    .truncate()
                                    .child(item.label),
                            )
                            .when_some(plugin, |r, (name, tip)| {
                                r.tooltip(p.tip(tip))
                                    .child(text(name, 11., p.muted).max_w(px(74.)).truncate())
                            })
                            .when(formats, |r| r.child(icon(CHEVRON, 12., p.sub))),
                    )
            }));
        deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(7.))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }
}
