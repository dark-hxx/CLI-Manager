//! 历史会话备份与恢复。检查可放弃，已确认的写入在离开页面后继续。
mod store;
#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests;

use super::{Sources, reader::Entry};
use crate::{
    model::Tool,
    style::{DOWN, REFRESH, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, Context, Div, FontWeight, Keystroke, ScrollStrategy, UniformListScrollHandle,
    prelude::*, px, rgb, uniform_list,
};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Weak},
    time::SystemTime,
};
use store::{Action, Backup, Issue, Listing};

#[derive(Default)]
pub(super) struct State {
    owner: Option<Arc<()>>,
    writing: bool,
    list: Listing,
    selected: Option<usize>,
    plan: Option<Result<(), Issue>>,
    confirm_restore: bool,
    menu: bool,
    cursor: usize,
    query: String,
    scroll: UniformListScrollHandle,
}

impl State {
    pub(super) fn on_blur(&mut self) -> Self {
        if self.writing {
            std::mem::take(self)
        } else {
            *self = Self::default();
            Self::default()
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.owner.is_some()
    }
    fn begin(&mut self, writing: bool) -> Weak<()> {
        let token = Arc::new(());
        let owner = Arc::downgrade(&token);
        self.owner = Some(token);
        self.writing = writing;
        self.menu = false;
        self.plan = None;
        self.confirm_restore = false;
        owner
    }
    fn selected(&self) -> Option<&Backup> {
        self.list.backups.get(self.selected?)
    }
    fn select(&mut self, i: usize) {
        self.menu = false;
        self.selected = Some(i);
        self.confirm_restore = false;
        self.plan = None;
    }
    pub(super) fn close(&mut self) {
        self.menu = false;
    }
    pub(super) fn insert(&mut self, value: &str) -> bool {
        if !self.menu {
            return false;
        }
        if !value.chars().any(char::is_control) && self.query.len() + value.len() <= 256 {
            self.query.push_str(value);
            self.cursor = 0;
            self.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
        }
        true
    }
    fn options(&self) -> impl Iterator<Item = (usize, &Backup)> {
        let q = self.query.to_lowercase();
        self.list.backups.iter().enumerate().filter(move |(_, b)| {
            q.is_empty()
                || b.record
                    .relative
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&q)
                || b.record.tool.label().to_lowercase().contains(&q)
        })
    }
}

impl Issue {
    fn label(self, ui: &Workspace) -> &'static str {
        match self {
            Self::Io => ui.t(
                "磁盘操作失败，请检查空间和写入权限",
                "Disk error. Check space and write permissions.",
            ),
            Self::Unsafe => ui.t(
                "目录缺失，或包含链接、无效路径或不受支持的文件",
                "Missing folder, link, unsafe path or unsupported file.",
            ),
            Self::Changed => ui.t(
                "来源或文件已变化，请刷新后重试",
                "Source or file changed. Refresh and retry.",
            ),
            Self::Occupied => ui.t(
                "文件不可用，请关闭相关 CLI 并检查权限",
                "File unavailable. Close the CLI and check permissions.",
            ),
            Self::Invalid => ui.t("备份清单无效", "Invalid backup manifest."),
            #[cfg(target_os = "macos")]
            Self::DifferentVolume => ui.t(
                "历史文件与备份目录不在同一卷，已保留原件",
                "History and backups are on different volumes. Originals kept.",
            ),
            Self::Conflict => ui.t(
                "原位置已有文件，不能覆盖",
                "A file already exists at this location. Overwrite refused.",
            ),
        }
    }
}

fn archive_batch(base: &Path, sources: &Sources, entries: Vec<Entry>) -> (usize, Option<Issue>) {
    let mut count = 0;
    let mut issue = None;
    // 父子会话为一组，子项锁定或备份失败时整组保留；独立会话仍可继续。
    let mut groups: Vec<Vec<Entry>> = Vec::new();
    let mut by_root = HashMap::new();
    for entry in entries {
        let group = *by_root
            .entry(entry.root_id.unwrap_or(entry.id))
            .or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
        groups[group].push(entry);
    }
    for group in groups {
        match store::archive(base, sources, &group) {
            Ok(()) => count += group.len(),
            Err(e) => {
                issue.get_or_insert(e);
            }
        }
    }
    if count > 0 {
        let _ = store::cleanup(base, sources, SystemTime::now());
    }
    (count, issue)
}

impl Workspace {
    pub(crate) fn history_writing(&self) -> bool {
        self.sessions.recovery.writing
    }

    fn active_history_record(&self, entry: &Entry) -> bool {
        let parent = entry
            .root_id
            .and_then(|id| self.sessions.entry(id))
            .unwrap_or(entry);
        self.tabs
            .iter()
            .filter(|t| t.live() && t.tool == entry.tool)
            .filter_map(|t| self.agents.live_source(t.id))
            .any(|s| {
                super::same_directory(&s.file, entry.path())
                    || super::same_directory(&s.file, parent.path())
                    || (super::same_directory(&s.root, &parent.root)
                        && parent.native_id.as_deref() == Some(&s.parent))
            })
    }

    fn active_cli(&self, tool: Tool) -> bool {
        self.tabs.iter().any(|tab| tab.live() && tab.tool == tool)
    }

    fn active_wsl_cli(&self, entry: &Entry) -> bool {
        let Some((distro, _)) = crate::wsl::unc(entry.path()) else {
            return false;
        };
        self.tabs
            .iter()
            .filter(|tab| tab.live() && tab.tool == entry.tool)
            .any(|tab| match tab.session() {
                Some(session) => session.wsl.as_ref().is_some_and(|place| {
                    place
                        .distro
                        .as_deref()
                        .is_some_and(|active| active.eq_ignore_ascii_case(&distro))
                }),
                // A just-starting WSL CLI has not published its Session yet.
                None => self
                    .prefs
                    .project(tab.project)
                    .and_then(|project| crate::wsl::place(project, tab.tool))
                    .and_then(|place| place.distro)
                    .is_some_and(|active| active.eq_ignore_ascii_case(&distro)),
            })
    }

    fn writing_complete(&mut self, msg: String, cx: &mut Context<Self>) {
        self.sessions.recovery = State::default();
        if self.page == Page::Sessions {
            self.refresh_sessions(cx);
        } else if self.in_history_sources() {
            self.refresh_history_backups(cx);
        }
        self.show(msg, cx);
    }

    pub(super) fn archive_history(&mut self, entries: Vec<Entry>, cx: &mut Context<Self>) {
        if entries.is_empty() || self.page != Page::Sessions || self.sessions.recovery.busy() {
            return;
        }
        if entries.iter().any(|e| {
            self.active_history_record(e)
                || (cfg!(target_os = "macos") && self.active_cli(e.tool))
                || self.active_wsl_cli(e)
        }) {
            self.show(
                self.t(
                    "请先关闭对应 CLI 终端",
                    "Close the corresponding CLI terminals first",
                ),
                cx,
            );
            return;
        }
        let sources = self.prefs.session_sources.clone();
        let total = entries.len();
        let token = self.sessions.recovery.begin(true);
        let task = cx.background_spawn(async move {
            match store::base() {
                Ok(base) => archive_batch(&base, &sources, entries),
                Err(issue) => (0, Some(issue)),
            }
        });
        cx.spawn(async move |this, cx| {
            let (done, error) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let msg = if let Some(e) = error {
                    format!(
                        "{} {done} · {} {} · {}",
                        ui.t("已删除", "Deleted"),
                        ui.t("失败", "Failed"),
                        total - done,
                        e.label(ui)
                    )
                } else {
                    format!(
                        "{} {done} · {}",
                        ui.t("已删除", "Deleted"),
                        ui.t(
                            "可从历史会话设置还原",
                            "Restore from session history settings"
                        )
                    )
                };
                if done > 0 {
                    ui.sessions.invalidate_index();
                }
                ui.writing_complete(msg, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn refresh_history_backups(&mut self, cx: &mut Context<Self>) {
        if self.history_writing() || !self.in_history_sources() {
            return;
        }
        self.sessions.recovery = State::default();
        let token = self.sessions.recovery.begin(false);
        let sources = self.prefs.session_sources.clone();
        let task = cx
            .background_spawn(async move { store::list(store::base().ok().as_deref(), &sources) });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 || !ui.in_history_sources() {
                    return;
                }
                let state = &mut ui.sessions.recovery;
                state.owner = None;
                state.list = list;
                state.selected = (!state.list.backups.is_empty()).then_some(0);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn restore_history(&mut self, action: Action, cx: &mut Context<Self>) {
        if action == Action::Restore && !self.provider_writable(cx) {
            return;
        }
        let state = &self.sessions.recovery;
        if !self.in_history_sources()
            || state.busy()
            || state.menu
            || (action == Action::Restore && (state.plan != Some(Ok(())) || !state.confirm_restore))
        {
            return;
        }
        let Some(item) = state.selected().cloned() else {
            return;
        };
        if self.active_cli(item.record.tool) {
            self.sessions.recovery.plan = Some(Err(Issue::Occupied));
            cx.notify();
            return;
        }
        self.blur_source();
        let token = self.sessions.recovery.begin(action == Action::Restore);
        let sources = self.prefs.session_sources.clone();
        let task = cx.background_spawn(async move {
            store::base().and_then(|base| store::restore(&base, &sources, &item, action))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                if action == Action::Restore {
                    let msg = match result {
                        Ok(()) => {
                            ui.sessions.invalidate_index();
                            ui.t("已还原会话文件", "Session file restored")
                        }
                        Err(e) => e.label(ui),
                    };
                    ui.writing_complete(msg.to_owned(), cx);
                } else {
                    let state = &mut ui.sessions.recovery;
                    state.owner = None;
                    state.plan = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn cleanup_history(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        if !self.in_history_sources() || self.sessions.recovery.busy() {
            return;
        }
        self.blur_source();
        let token = self.sessions.recovery.begin(true);
        let sources = self.prefs.session_sources.clone();
        let task = cx.background_spawn(async move {
            store::base().and_then(|base| store::cleanup(&base, &sources, SystemTime::now()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let message = match result {
                    Ok(count) => format!("{} {count}", ui.t("已清理备份：", "Backups removed:")),
                    Err(issue) => issue.label(ui).to_owned(),
                };
                ui.writing_complete(message, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn export_manifest(&mut self, cx: &mut Context<Self>) {
        if self.picking || !self.in_history_sources() || self.sessions.recovery.busy() {
            return;
        }
        let Some(item) = self.sessions.recovery.selected().cloned() else {
            return;
        };
        self.picking = true;
        let rx = cx.prompt_for_new_path(Path::new(""), Some("CLI-Manager-manifest.json"));
        cx.spawn(async move |this, cx| {
            let chosen = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.in_history_sources()
                    || ui.sessions.recovery.busy()
                    || ui.sessions.recovery.selected() != Some(&item)
                {
                    return;
                }
                let path = match chosen {
                    Ok(Ok(Some(path))) => path,
                    Ok(Ok(None)) => return,
                    _ => {
                        ui.show(
                            ui.t("无法选择清单保存位置", "Could not select an export path"),
                            cx,
                        );
                        return;
                    }
                };
                let state = &mut ui.sessions.recovery;
                let plan = state.plan;
                let token = state.begin(true);
                let task = cx.background_spawn(async move {
                    store::base().and_then(|base| store::export(&base, &item, &path))
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |ui, cx| {
                        if token.strong_count() == 0 {
                            return;
                        }
                        if ui.in_history_sources() {
                            let state = &mut ui.sessions.recovery;
                            state.writing = false;
                            state.owner = None;
                            state.plan = plan;
                        } else {
                            ui.sessions.recovery = State::default();
                        }
                        let msg = match result {
                            Ok(()) => ui.t("已导出备份清单", "Backup manifest exported"),
                            Err(Issue::Conflict) => ui.t(
                                "目标已存在，请另选文件名",
                                "File exists. Choose a new filename.",
                            ),
                            Err(e) => e.label(ui),
                        };
                        ui.show(msg, cx);
                    });
                })
                .detach();
            });
        })
        .detach();
    }

    pub(super) fn recovery_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let state = &mut self.sessions.recovery;
        if state.confirm_restore && key.key == "escape" {
            state.confirm_restore = false;
            cx.notify();
            return true;
        }
        if !state.menu {
            return false;
        }
        match key.key.as_str() {
            "escape" | "tab" => state.close(),
            "up" => state.cursor = state.cursor.saturating_sub(1),
            "down" => {
                if state.options().nth(state.cursor + 1).is_some() {
                    state.cursor += 1;
                }
            }
            "enter" => {
                let index = state.options().nth(state.cursor).map(|(i, _)| i);
                if let Some(i) = index {
                    state.select(i);
                }
            }
            "backspace" => {
                state.query.pop();
                state.cursor = 0;
            }
            "v" if key.modifiers.control => self.paste(cx),
            _ => return key.modifiers.control || key.modifiers.alt,
        }
        let state = &self.sessions.recovery;
        if state.menu {
            state
                .scroll
                .scroll_to_item(state.cursor, ScrollStrategy::Nearest);
        }
        cx.notify();
        true
    }

    pub(super) fn history_backup_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.recovery;
        let count = state.list.backups.len();
        let ready_root = state.list.base.is_some() && !state.busy();
        let mut heading = row()
            .gap(px(8.))
            .flex_wrap()
            .child(
                text(self.t("备份与恢复", "Backup and recovery"), 14., p.sub)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(gpui::div().flex_1());
        if let Some(path) = state.list.base.clone() {
            heading = heading.child(
                p.button("backup-open", self.t("打开目录", "Open folder"))
                    .h(px(30.))
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&path))),
            );
        }
        heading = heading
            .child(
                p.button("backup-cleanup", self.t("立即清理", "Clean up now"))
                    .h(px(30.))
                    .when(ready_root, |b| {
                        b.on_click(cx.listener(|ui, _, _, cx| ui.cleanup_history(cx)))
                    })
                    .when(!ready_root, |b| b.opacity(0.45)),
            )
            .child(
                p.icon_button("backup-refresh", REFRESH)
                    .tooltip(p.tip(self.t("刷新", "Refresh")))
                    .when(!state.busy(), |b| {
                        b.on_click(cx.listener(|ui, _, _, cx| ui.refresh_history_backups(cx)))
                    })
                    .when(state.busy(), |b| b.opacity(0.45)),
            );
        let description=self.t("历史会话安全备份保存在 CLI-Manager 数据目录的 backups 子目录。默认保留 7 天或 1 GiB，只清理已恢复且原件内容一致的副本。未恢复、执行中及异常备份受保护。",
            "Session backups are stored in the CLI-Manager data folder under backups. After 7 days or above 1 GiB, only restored, identical copies are removed. Pending, incomplete and unrecovered backups are protected.");
        let mut panel = col()
            .gap(px(7.))
            .flex_none()
            .min_w_0()
            .child(heading)
            .child(text(description, 12., p.sub).line_height(px(18.)))
            .when(cfg!(target_os = "macos"), |panel| {
                panel.child(text(self.t(
                    "macOS 仅归档与备份目录同卷的会话。删除前请关闭对应类型的 CLI。",
                    "macOS archives sessions on the backup volume only. Close that CLI before deleting.",
                ), 12., p.sub).line_height(px(18.)))
            });
        let mut card = col()
            .min_w_0()
            .gap(px(11.))
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .p(px(15.))
            .rounded_lg();
        if let Some(path) = &state.list.base {
            card = card
                .child(
                    text(path.display().to_string(), 13., p.sub)
                        .truncate()
                        .id("backup-root")
                        .tooltip(p.tip(path.display().to_string())),
                )
                .child(
                    row()
                        .gap(px(7.))
                        .flex_wrap()
                        .child(
                            p.badge(if cfg!(target_os = "macos") {
                                "macOS"
                            } else {
                                "windows"
                            })
                            .text_color(rgb(p.blue)),
                        )
                        .child(p.badge(format!(
                            "{:.2} MiB / {:.1} GiB",
                            state.list.bytes as f64 / 1048576.,
                            store::MAX_BYTES as f64 / 1073741824.
                        )))
                        .child(p.badge("7d"))
                        .child(
                            p.badge(format!(
                                "{} {}",
                                self.t("受保护", "Protected"),
                                state.list.protected
                            ))
                            .text_color(rgb(p.accent)),
                        ),
                );
        }
        if state.list.partial {
            panel = panel.child(text(
                self.t(
                    "部分目录或清单无法读取，结果可能不完整。",
                    "Some folders or manifests could not be read. Results may be incomplete.",
                ),
                12.,
                p.red,
            ));
        }
        let prompt = if state.writing {
            self.t("正在写入，请稍候…", "Saving…")
        } else if state.busy() {
            self.t("正在检查…", "Checking…")
        } else if count == 0 {
            self.t("暂无可还原的备份", "No recoverable backups")
        } else {
            self.t("选择要恢复的会话备份", "Select a session backup")
        };
        let label = if state.menu {
            if state.query.is_empty() {
                self.t("输入工具或原路径搜索", "Search tool or original path")
                    .to_owned()
            } else {
                state.query.clone()
            }
        } else if let Some(item) = state.selected() {
            backup_label(item)
        } else {
            prompt.to_owned()
        };
        let guide = self.t(
            "先选择一条自动识别到的备份，再检查恢复条件。请启用原来源并关闭对应 CLI，不会覆盖已有文件。",
            "Check the original location, file identity and contents before restoring. Existing files are never overwritten.",
        );
        let mut body = col()
            .gap(px(8.))
            .p(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .bg(rgb(p.panel))
            .child(
                text(self.t("恢复历史会话", "Restore history"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(guide, 12., p.sub).line_height(px(17.)))
            .child(
                text(
                    self.t("选择要恢复的会话备份", "Select a session backup"),
                    12.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                row()
                    .id("backup-picker")
                    .w_full()
                    .h(px(30.))
                    .px(px(9.))
                    .gap(px(6.))
                    .border_1()
                    .border_color(rgb(if state.menu { p.accent } else { p.line }))
                    .bg(rgb(p.panel))
                    .rounded_md()
                    .child(text(label, 12., p.sub).min_w_0().flex_1().truncate())
                    .child(icon(DOWN, 12., p.sub))
                    .when(count != 0 && !state.busy(), |el| {
                        el.cursor_pointer().on_click(cx.listener(|ui, _, w, cx| {
                            w.focus(&ui.focus, cx);
                            ui.blur_source();
                            ui.sessions.naming.blur();
                            let state = &mut ui.sessions.recovery;
                            state.menu = !state.menu;
                            state.confirm_restore = false;
                            state.plan = None;
                            state.query.clear();
                            state.cursor = state.selected.unwrap_or_default();
                            state
                                .scroll
                                .scroll_to_item(state.cursor, ScrollStrategy::Nearest);
                            cx.notify();
                        }))
                    }),
            );
        if state.menu {
            let matches: Vec<_> = state.options().map(|(index, _)| index).collect();
            if matches.is_empty() {
                body = body.child(
                    text(self.t("未找到匹配项", "No matching backups"), 12., p.muted).p(px(8.)),
                );
            } else {
                let height = px(matches.len().min(5) as f32 * 29.);
                let menu = uniform_list(
                    "backup-options",
                    matches.len(),
                    cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                        let state = &ui.sessions.recovery;
                        range
                            .filter_map(|pos| {
                                let index = *matches.get(pos)?;
                                let item = state.list.backups.get(index)?;
                                Some(
                                    row()
                                        .id(("backup-choice", index))
                                        .h(px(29.))
                                        .px(px(8.))
                                        .flex_none()
                                        .cursor_pointer()
                                        .when(pos == state.cursor, |el| el.bg(rgb(p.active)))
                                        .hover(move |s| s.bg(rgb(p.hover)))
                                        .child(
                                            text(backup_label(item), 12., p.text)
                                                .min_w_0()
                                                .truncate(),
                                        )
                                        .tooltip(p.tip(item.record.relative.display().to_string()))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.sessions.recovery.select(index);
                                            cx.notify();
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .track_scroll(&state.scroll)
                .h(height)
                .w_full()
                .bg(rgb(p.panel));
                body = body.child(menu);
            }
        } else if let Some(item) = state.selected() {
            let path = item.root.join(&item.record.relative).display().to_string();

            let ready = state.plan == Some(Ok(()));
            body = body
                .child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .child(p.badge(item.record.tool.label()).text_color(rgb(p.blue)))
                        .child(p.badge(self.t("删除会话", "Deleted session")))
                        .child(text(
                            format!("{} · {} B", backup_time(item), item.record.size),
                            12.,
                            p.sub,
                        )),
                )
                .child(
                    text(
                        format!("{} {}", self.t("原位置：", "Original path:"), path),
                        12.,
                        p.text,
                    )
                    .font_family(crate::platform::CODE_FONT),
                )
                .child(
                    row()
                        .gap(px(7.))
                        .flex_wrap()
                        .child(
                            p.button(
                                "backup-check",
                                if state.busy() {
                                    prompt
                                } else {
                                    self.t("检查恢复条件", "Check restore")
                                },
                            )
                            .h(px(28.))
                            .when(!state.busy(), |b| {
                                b.on_click(
                                    cx.listener(|ui, _, _, cx| {
                                        ui.restore_history(Action::Check, cx)
                                    }),
                                )
                            }),
                        )
                        .child(
                            p.button(
                                "backup-manifest",
                                self.t("导出 manifest", "Export manifest"),
                            )
                            .h(px(28.))
                            .when(!state.busy(), |b| {
                                b.on_click(cx.listener(|ui, _, _, cx| ui.export_manifest(cx)))
                            })
                            .when(state.busy(), |b| b.opacity(0.45)),
                        )
                        .child(
                            p.button("backup-restore", self.t("执行恢复", "Restore"))
                                .h(px(28.))
                                .when(ready && !state.confirm_restore, |b| {
                                    b.on_click(cx.listener(|ui, _, _, cx| {
                                        ui.sessions.recovery.confirm_restore = true;
                                        cx.notify();
                                    }))
                                })
                                .when(!ready || state.confirm_restore, |b| b.opacity(0.45)),
                        ),
                );
            if state.confirm_restore {
                body = body.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(text(
                            self.t(
                                "确定将会话恢复到上述原位置？",
                                "Restore this session at its original location?",
                            ),
                            12.,
                            p.text,
                        ))
                        .child(
                            p.button("backup-cancel", self.t("取消", "Cancel"))
                                .h(px(28.))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.sessions.recovery.confirm_restore = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            p.button("backup-confirm", self.t("确认恢复", "Confirm restore"))
                                .h(px(28.))
                                .bg(rgb(p.red))
                                .text_color(rgb(p.on_primary))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.restore_history(Action::Restore, cx)
                                })),
                        ),
                );
            }
            if let Some(result) = state.plan {
                let (message, color) = match result {
                    Ok(()) => (
                        self.t(
                            "检查通过。确认已关闭相关 CLI（包括外部终端）后再还原。",
                            "Ready. Close the CLI, including any external terminals, before restoring.",
                        ),
                        p.green,
                    ),
                    Err(e) => (e.label(self), p.red),
                };
                body = body.child(text(message, 12., color));
            }
        }
        panel.child(card.child(body.when(state.menu, |body| {
            body.on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.sessions.recovery.close();
                cx.notify();
            }))
        })))
    }
}

fn backup_time(item: &Backup) -> String {
    jiff::Timestamp::try_from(item.record.time)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

fn backup_label(item: &Backup) -> String {
    format!(
        "{} · {} · {}",
        item.record.tool.label(),
        item.record.relative.display(),
        backup_time(item)
    )
}
