use super::*;
use crate::style::{CODE, FILE, PASTE, TRASH};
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

struct Item {
    command: Command,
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
        if !self.in_files() || self.files.writing || self.files.preview.is_some() {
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
        Some(FileMenu {
            target: Selection {
                project: self.project_id()?,
                root: self.project_dir()?.to_owned(),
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
                command,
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
                "M9 3l2 6 6 2-6 2-2 6-2-6-5-2 5-2Z M18 2v6 M15 5h6",
                false,
                true,
            );
            add(
                Relative,
                self.t("复制相对路径", "Copy relative path").into(),
                "M9 15l6-6 M11 6l2-2a5 5 0 017 7l-3 3 M13 18l-2 2a5 5 0 01-7-7l3-3",
                false,
                true,
            );
            return items;
        }
        let root = menu.path.as_os_str().is_empty();
        let count = menu.target.paths.len();
        let ready = self.files.pending.is_none();
        let paste = ready
            && self
                .files
                .clipboard
                .as_ref()
                .is_some_and(|c| c.source.current(self));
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
                    CHEVRON,
                    false,
                    ready,
                );
            }
        }
        if !root {
            if !menu.folder && self.git.can_diff(&menu.path) {
                add(
                    Diff,
                    self.t("打开差异", "Open diff").into(),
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
                (
                    Cut,
                    "剪切选中项",
                    "Cut selected",
                    "M8 8l12 12 M8 16L20 4 M9 6a3 3 0 11-6 0 3 3 0 016 0 M9 18a3 3 0 11-6 0 3 3 0 016 0",
                ),
                (Trash, "删除选中项", "Delete selected", TRASH),
            ] {
                add(
                    cmd,
                    format!("{} ({count})", self.t(zh, en)),
                    glyph,
                    false,
                    cmd != Trash || (cfg!(windows) && ready),
                );
            }
            if !menu.folder {
                add(Paste, self.t("粘贴", "Paste").into(), PASTE, false, paste);
            }
        }
        add(
            Reveal,
            self.t("打开所在文件夹", "Open containing folder").into(),
            "M3 19V5h7l2 3h9v3 M3 19l3-8h16l-3 8Z",
            root,
            true,
        );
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
        items
    }

    fn file_menu_action(&mut self, cmd: Command, cx: &mut Context<Self>) {
        if cmd == Command::Formats {
            if let Some(m) = self.menu.as_mut().and_then(|m| m.files.as_mut()) {
                m.formats = true;
                m.cursor = Some(0);
                m.scroll = ScrollHandle::new();
            }
            cx.notify();
        } else if let Some(menu) = self.menu.take().and_then(|m| m.files) {
            self.run_file_command(menu, cmd, cx);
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
                    && (key == "enter" || item.command == Command::Formats)
                {
                    self.file_menu_action(item.command, cx);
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
        let list = col()
            .id("file-context")
            .occlude()
            .w(px(
                if matches!(self.lang(), crate::model::Language::Chinese) {
                    168.
                } else {
                    218.
                },
            ))
            .max_h(viewport.height - px(18.))
            .track_scroll(&menu.scroll)
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(px(10.))
            .shadow_lg()
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                if ui.menu.as_ref().is_some_and(|m| m.files.is_some()) {
                    ui.menu = None;
                    cx.notify();
                }
            }))
            .children(
                self.file_items(menu)
                    .into_iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let cmd = item.command;
                        let danger = cmd == Command::Trash;
                        col()
                            .flex_none()
                            .when(item.separator, |r| {
                                r.child(div().mx(px(3.)).my(px(4.)).h(px(1.)).bg(rgb(p.line)))
                            })
                            .child(
                                row()
                                    .id(("file-command", i))
                                    .h(px(28.))
                                    .rounded_md()
                                    .px(px(8.))
                                    .gap(px(8.))
                                    .when(!item.enabled, |r| r.opacity(0.43))
                                    .when(menu.cursor == Some(i), |r| r.bg(rgb(p.active)))
                                    .when(item.enabled, |r| {
                                        r.cursor_pointer()
                                            .hover(move |r| r.bg(rgb(p.hover)))
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                ui.file_menu_action(cmd, cx)
                                            }))
                                    })
                                    .child(icon(
                                        item.glyph,
                                        13.,
                                        if danger { p.red } else { p.sub },
                                    ))
                                    .child(
                                        text(item.label, 12., if danger { p.red } else { p.text })
                                            .flex_1()
                                            .truncate(),
                                    )
                                    .when(cmd == Command::Formats, |r| {
                                        r.child(icon(CHEVRON, 12., p.sub))
                                    }),
                            )
                    }),
            );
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
