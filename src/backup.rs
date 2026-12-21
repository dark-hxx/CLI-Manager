//! 本地备份页面只负责选取、预览与确认。实际恢复由工作区写入器串行执行。
mod storage;

use crate::{
    model::Settings,
    settings::Section,
    style::{CHECK, FILE, FOLDER, HISTORY, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{Div, FontWeight, Keystroke, PathPromptOptions, prelude::*, px, rgb};
use std::path::PathBuf;
use storage::Issue;

#[derive(Default)]
pub(crate) struct Backups {
    directory: Option<PathBuf>,
    created: Option<PathBuf>,
    preview: Option<Box<Preview>>,
    issue: Option<Issue>,
    busy: bool,
    generation: u64,
    pub(crate) legacy: crate::legacy_import::State,
}

struct Preview {
    file: PathBuf,
    snapshot: Settings,
    confirming: bool,
}

enum Update {
    Directory(PathBuf),
    Created(PathBuf),
    Preview(Box<Preview>),
}

impl Backups {
    pub(crate) fn directory_selected(&self) -> bool {
        self.directory.is_some()
    }

    pub(crate) fn blur(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.preview = None;
        self.issue = None;
        self.busy = false;
        self.legacy.blur();
    }

    pub(crate) fn busy(&self) -> bool {
        self.busy || self.legacy.busy()
    }

    fn begin(&mut self) -> u64 {
        self.blur();
        self.busy = true;
        self.generation
    }

    fn finish(&mut self, generation: u64, result: Result<Update, Issue>) {
        if !self.busy || generation != self.generation {
            return;
        }
        self.busy = false;
        match result {
            Err(issue) => self.issue = Some(issue),
            Ok(Update::Directory(path)) => {
                self.directory = Some(path);
                self.created = None;
            }
            Ok(Update::Created(file)) => self.created = Some(file),
            Ok(Update::Preview(preview)) => self.preview = Some(preview),
        }
    }
}

impl Workspace {
    pub(crate) fn preview_legacy_workspace(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        if self.picking || self.restoring || self.backups.busy() || self.history_writing() {
            return;
        }
        self.reset_input();
        self.section = Section::Backup;
        let generation = self.backups.begin();
        self.backup_io(
            generation,
            move || {
                if !crate::extensions::local_drive_metadata(&file)
                    .is_some_and(|m| m.is_file() && m.len() <= 32 * 1024 * 1024)
                {
                    return Err(Issue::Io);
                }
                let data = std::fs::read(&file).map_err(|_| Issue::Io)?;
                let snapshot = Settings::from_bytes(&data).map_err(|_| Issue::Format)?;
                Ok(Update::Preview(Box::new(Preview {
                    file,
                    snapshot,
                    confirming: false,
                })))
            },
            cx,
        );
    }
    pub(crate) fn backup_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Settings || self.section != Section::Backup {
            return false;
        }
        if self.restoring {
            return false;
        }
        if key.key == "escape"
            && (self.backups.preview.is_some() || self.backups.legacy.preview_open())
        {
            self.backups.blur();
            cx.notify();
            return true;
        }
        let mods = key.modifiers;
        if !mods.control
            || mods.alt
            || mods.shift
            || self.backups.preview.is_some()
            || self.backups.legacy.busy()
        {
            return false;
        }
        match key.key.as_str() {
            "d" => self.pick_backup(false, cx),
            "b" => self.create_backup(cx),
            "i" => self.pick_backup(true, cx),
            _ => return false,
        }
        true
    }

    fn backup_io(
        &mut self,
        generation: u64,
        work: impl FnOnce() -> Result<Update, Issue> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.backups.finish(generation, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_backup(&mut self, import: bool, cx: &mut Context<Self>) {
        if self.picking || self.restoring || self.backups.busy() {
            return;
        }
        self.picking = true;
        let generation = self.backups.begin();
        let prompt = if import {
            self.t("选择 .fardock 备份文件", "Select a .fardock backup")
        } else {
            self.t("选择本地备份目录", "Choose a local backup folder")
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: import,
            directories: !import,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let selected = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if ui.page != Page::Settings
                    || ui.section != Section::Backup
                    || generation != ui.backups.generation
                {
                    return;
                }
                let path = match selected {
                    Ok(Ok(paths)) => paths.and_then(|items| items.into_iter().next()),
                    _ => return ui.backups.finish(generation, Err(Issue::Io)),
                };
                let Some(file) = path else {
                    ui.backups.blur();
                    return;
                };
                ui.backup_io(
                    generation,
                    move || {
                        if import {
                            let snapshot = storage::read(&file)?;
                            Ok(Update::Preview(Box::new(Preview {
                                file,
                                snapshot,
                                confirming: false,
                            })))
                        } else {
                            storage::directory(file).map(Update::Directory)
                        }
                    },
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    fn create_backup(&mut self, cx: &mut Context<Self>) {
        if self.backups.busy() || self.picking || self.restoring {
            return;
        }
        let Some(directory) = self.backups.directory.clone() else {
            self.pick_backup(false, cx);
            return;
        };
        let snapshot = self.prefs.clone();
        let generation = self.backups.begin();
        self.backups.created = None;
        self.backup_io(
            generation,
            move || storage::create(directory, &snapshot).map(Update::Created),
            cx,
        );
    }

    fn accept_backup(&mut self, cx: &mut Context<Self>) {
        if self.backups.busy()
            || self.picking
            || self.restoring
            || !self.tabs.is_empty()
            || self.page != Page::Settings
            || self.section != Section::Backup
        {
            return;
        }
        if let Some(preview) = self.backups.preview.take()
            && preview.confirming
        {
            // 使用已预览的同一份快照，确认后绝不按路径重新读取可能已被替换的文件。
            self.backups.blur();
            self.restore_backup(preview.snapshot, cx);
            cx.notify();
        }
    }

    fn backup_issue(&self, issue: Issue) -> &'static str {
        match issue {
            Issue::Io => self.t("无法读取或创建备份，请检查权限和可用空间。", "Cannot read or create the backup. Check permissions and free space."),
            Issue::Location => self.t("请选择存在的本地文件或目录，不支持网络盘、链接和目录联接。", "Choose an existing local file or folder, not a network drive, link or junction."),
            Issue::Format => self.t("备份格式或工作区配置无效，请选择兼容的 .fardock 文件。", "Invalid or unsupported workspace. Select a compatible .fardock backup."),
            Issue::Protection => self.t("无法加密或解密。请检查文件是否损坏，并使用原电脑上的 Windows 用户。", "Protection failed. Check the file and use the original Windows account on this PC."),
            Issue::TooLarge => self.t("备份超过 8 MiB 上限，未写入任何配置。", "The 8 MiB limit was exceeded. No settings were written."),
        }
    }

    fn backup_preview(&self, preview: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let incoming = &preview.snapshot;
        let current = &self.prefs;
        let summary = [
            (
                self.t("项目", "Projects"),
                current.projects.len(),
                incoming.projects.len(),
            ),
            (
                self.t("目录", "Folders"),
                current.folders.len(),
                incoming.folders.len(),
            ),
            (
                self.t("供应商", "Providers"),
                current.providers.len(),
                incoming.providers.len(),
            ),
            (
                self.t("命令模板", "Templates"),
                current.templates.len(),
                incoming.templates.len(),
            ),
            (
                self.t("启动记录", "Launch history"),
                current.history.len(),
                incoming.history.len(),
            ),
        ];
        let path = preview.file.display().to_string();
        let can_restore = self.tabs.is_empty() && !self.picking;
        let mut panel = card(p)
            .child(row().gap(px(8.)).child(icon(HISTORY, 16., p.accent))
                .child(text(self.t("恢复预览","Restore preview"),14.,p.text).font_weight(FontWeight::SEMIBOLD))
                .child(p.badge(self.t("文件已验证","Verified"))))
            .child(text(&path,12.,p.sub).truncate().id("backup-source").tooltip(p.tip(path)))
            .child(row()
                .child(text(self.t("工作区内容","Workspace"),12.,p.muted).flex_1())
                .child(text(self.t("当前","Current"),12.,p.muted).w(px(78.)))
                .child(text(self.t("备份","Backup"),12.,p.muted).w(px(78.))))
            .children(summary.into_iter().map(|(label, before, after)| {
                row().child(text(label,13.,p.text).flex_1())
                    .child(text(before.to_string(),13.,p.sub).w(px(78.)))
                    .child(text(after.to_string(),13.,if before == after {p.sub} else {p.accent}).w(px(78.)))
            }))
            .child(text(self.t(
                "将整体替换工作区，包括偏好、连接与扩展清单。不会覆盖项目文件。",
                "Replaces the workspace, preferences, connections and extension library. Project files are unaffected."
            ),12.,p.sub).line_height(px(18.)));
        if !can_restore {
            panel = panel.child(text(
                self.t(
                    "恢复前请关闭所有终端标签。",
                    "Close all terminal tabs before restoring.",
                ),
                13.,
                p.red,
            ));
        } else if preview.confirming {
            panel = panel.child(text(self.t(
                "确认替换当前工作区？恢复前将自动另存原配置；备份失败时不会替换。",
                "Replace this workspace? CLI-Manager saves the original first and stops if that fails."
            ),13.,p.red).font_weight(FontWeight::MEDIUM));
        }
        let actions = row().gap(px(8.)).justify_end().child(
            p.button("backup-cancel", self.t("取消", "Cancel"))
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.backups.blur();
                    cx.notify();
                })),
        );
        panel.child(if preview.confirming {
            actions.child(
                p.primary("backup-confirm")
                    .h(px(32.))
                    .text_size(px(13.))
                    .child(self.t("确认替换", "Confirm replacement"))
                    .when(can_restore, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.accept_backup(cx)))
                    })
                    .when(!can_restore, |el| el.opacity(0.45).cursor_default()),
            )
        } else {
            actions.child(
                p.button("backup-review", self.t("恢复此备份…", "Restore backup…"))
                    .when(can_restore, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(draft) = &mut ui.backups.preview {
                                draft.confirming = true;
                                cx.notify();
                            }
                        }))
                    })
                    .when(!can_restore, |el| el.opacity(0.45).cursor_default()),
            )
        })
    }

    pub(crate) fn backup_page(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.backups;
        let busy = state.busy || state.legacy.busy() || self.picking || self.restoring;
        let local_busy = state.busy || (self.restoring && !state.legacy.busy());
        let ready = state.directory.is_some() && !busy;
        let location = state
            .directory
            .as_ref()
            .map(|dir| dir.display().to_string())
            .unwrap_or_else(|| self.t("尚未选择目录", "No folder selected").to_owned());
        let local = card(p)
            .child(row().gap(px(8.)).child(icon(FOLDER,16.,p.accent))
                .child(text(self.t("本地备份", "Local backup"),14.,p.text).font_weight(FontWeight::SEMIBOLD)))
            .child(row().gap(px(8.))
                .child(row().flex_1().min_w_0().h(px(32.)).px(px(10.)).bg(rgb(p.bg)).rounded_md()
                    .border_1().border_color(rgb(p.line)).id("backup-folder").tooltip(p.tip(location.clone()))
                    .child(text(location,13.,p.sub).truncate().flex_1().min_w_0()))
                .child(p.button("choose-backup-dir",self.t("选择目录","Choose folder"))
                    .tooltip(p.tip("Ctrl+D"))
                    .when(!busy,|el| el.on_click(cx.listener(|ui,_,_,cx| ui.pick_backup(false,cx))))
                    .when(busy,|el| el.opacity(0.45).cursor_default())))
            .child(row().gap(px(8.))
                .child(p.primary("create-backup").h(px(32.)).text_size(px(13.))
                    .child(self.t("立即备份", "Back up now"))
                    .tooltip(p.tip("Ctrl+B"))
                    .when(ready, |el| el.on_click(cx.listener(|ui,_,_,cx| ui.create_backup(cx))))
                    .when(!ready, |el| el.opacity(0.45).cursor_default()))
                .child(p.button("import-backup","").child(icon(FILE,14.,p.sub))
                    .child(self.t("导入备份…", "Import backup…"))
                    .tooltip(p.tip("Ctrl+I"))
                    .when(!busy, |el| el.on_click(cx.listener(|ui,_,_,cx| ui.pick_backup(true,cx))))
                    .when(busy,|el| el.opacity(0.45).cursor_default())))
            .child(text(self.t(
                "备份包含工作区配置和供应商绑定，不包含项目文件、终端内容或外部 CLI 配置。仅支持原电脑、原 Windows 用户恢复。",
                "Includes workspace settings and provider bindings, not project files, terminal contents or external CLI files. Restore on the same PC with the same Windows user."
            ),12.,p.sub).line_height(px(18.)));
        let mut body = col()
            .id("backup-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(self.settings_gutter())
            .py(px(20.))
            .gap(px(14.))
            .child(local)
            .child(self.cli_manager_import_card(p, cx));
        if local_busy {
            body = body.child(text(
                self.t("正在处理本地备份…", "Working with local backups…"),
                13.,
                p.sub,
            ));
        } else if let Some(issue) = state.issue {
            body = body.child(text(self.backup_issue(issue), 13., p.red));
        } else if let Some(preview) = &state.preview {
            body = body.child(self.backup_preview(preview, p, cx));
        } else if let Some(file) = &state.created {
            let label = format!("{}: {}", self.t("已创建", "Created"), file.display());
            body = body.child(
                row().gap(px(8.)).child(icon(CHECK, 16., p.green)).child(
                    text(&label, 13., p.green)
                        .truncate()
                        .id("backup-created")
                        .tooltip(p.tip(label)),
                ),
            );
        }
        col()
            .flex_1()
            .min_h_0()
            .child(self.settings_heading(
                self.t("同步", "Sync"),
                self.t(
                    "手动创建加密的 .fardock 备份，预览后恢复，或从旧版 CLI-Manager 导入工作区数据。",
                    "Create an encrypted .fardock backup, preview before restoring, or import workspace data from legacy CLI-Manager.",
                ),
                p,
                cx,
            ))
            .child(body)
    }
}

fn card(p: Theme) -> Div {
    col()
        .flex_none()
        .gap(px(10.))
        .p(px(16.))
        .rounded_lg()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

#[test]
fn leaving_settings_invalidates_pending_previews_and_confirmation() {
    let mut state = Backups::default();
    let preview = || {
        Update::Preview(Box::new(Preview {
            file: "fixture.fardock".into(),
            snapshot: Settings::default(),
            confirming: true,
        }))
    };
    let first = state.begin();
    state.blur();
    let next = state.begin();
    state.finish(first, Ok(preview()));
    assert!(state.busy && state.preview.is_none());
    state.finish(next, Ok(preview()));
    assert!(state.preview.as_ref().unwrap().confirming);
    state.blur();
    assert!(!state.busy && state.preview.is_none());
}
