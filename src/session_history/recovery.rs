//! 已启用来源下的本地归档。检查可放弃；已确认的移动在离开页面后继续，写入期间不接受重复请求。
mod store;
#[cfg(all(test, windows))]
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
    collections::HashSet,
    sync::{Arc, Weak},
};
use store::{Action, Backup, Issue, Listing};

#[derive(Default)]
pub(super) struct State {
    owner: Option<Arc<()>>,
    writing: bool,
    list: Listing,
    selected: Option<usize>,
    plan: Option<Result<(), Issue>>,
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
        owner
    }
    fn selected(&self) -> Option<&Backup> {
        self.list.backups.get(self.selected?)
    }
    fn select(&mut self, i: usize) {
        self.menu = false;
        self.selected = Some(i);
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
            Self::Conflict => ui.t(
                "原位置已有文件，不能覆盖",
                "A file already exists at this location. Overwrite refused.",
            ),
        }
    }
}

fn archive_batch(sources: &Sources, entries: Vec<Entry>) -> (usize, Option<Issue>) {
    let mut count = 0;
    let mut issue = None;
    let mut blocked = HashSet::new();
    // 工作台提交顺序为子项优先；若某个子项失败，不再移走其主会话。
    for entry in entries {
        if blocked.contains(&entry.id) {
            continue;
        }
        match store::archive(sources, &entry) {
            Ok(()) => count += 1,
            Err(e) => {
                issue.get_or_insert(e);
                if let Some(root) = entry.root_id {
                    blocked.insert(root);
                }
            }
        }
    }
    (count, issue)
}

impl Workspace {
    pub(crate) fn history_writing(&self) -> bool {
        self.sessions.recovery.writing
    }

    fn active_cli(&self, tool: Tool) -> bool {
        self.tabs.iter().any(|tab| tab.live() && tab.tool == tool)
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
        if entries.iter().any(|e| self.active_cli(e.tool)) {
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
        let task = cx.background_spawn(async move { archive_batch(&sources, entries) });
        cx.spawn(async move |this, cx| {
            let (done, error) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let msg = if let Some(e) = error {
                    format!(
                        "{} {done} · {} {} · {}",
                        ui.t("已归档", "Archived"),
                        ui.t("失败", "Failed"),
                        total - done,
                        e.label(ui)
                    )
                } else {
                    format!(
                        "{} {done} · {}",
                        ui.t("已归档", "Archived"),
                        ui.t(
                            "可从历史会话设置还原",
                            "Restore from session history settings"
                        )
                    )
                };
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
        let task = cx.background_spawn(async move { store::list(&sources) });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 || !ui.in_history_sources() {
                    return;
                }
                let state = &mut ui.sessions.recovery;
                state.owner = None;
                state.list = list;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn restore_history(&mut self, action: Action, cx: &mut Context<Self>) {
        let state = &self.sessions.recovery;
        if !self.in_history_sources()
            || state.busy()
            || state.menu
            || (action == Action::Restore && state.plan != Some(Ok(())))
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
        let task = cx.background_spawn(async move { store::restore(&sources, &item, action) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                if action == Action::Restore {
                    let msg = match result {
                        Ok(()) => ui.t("已还原会话文件", "Session file restored"),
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

    pub(super) fn recovery_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let state = &mut self.sessions.recovery;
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
        let total = state
            .list
            .backups
            .iter()
            .fold(0u64, |n, b| n.saturating_add(b.record.size));
        let mut heading = row()
            .gap(px(8.))
            .flex_wrap()
            .child(
                text(self.t("历史备份", "History backups"), 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(p.badge(format!(
                "{count} {} · {:.2} MiB",
                self.t("条", "items"),
                total as f64 / 1048576.
            )))
            .child(gpui::div().flex_1());
        if let Some(item) = state.selected() {
            let path = item.dir.clone();
            heading = heading.child(
                p.button("backup-open", self.t("打开备份目录", "Open backup folder"))
                    .h(px(28.))
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
            );
        }
        let description = self.t(
            "删除会话时，原件会移到该来源下的 .fardock-history-backups，不自动清理。仅列出已启用来源中的 FarDock 归档。",
            "Deleted sessions move to .fardock-history-backups under their source. No automatic cleanup. Only FarDock archives from enabled sources are listed.",
        );
        let mut panel = col()
            .gap(px(7.))
            .flex_none()
            .min_w_0()
            .child(
                heading.child(
                    p.button("backup-refresh", "")
                        .h(px(28.))
                        .child(icon(REFRESH, 13., p.sub))
                        .child(self.t("刷新", "Refresh"))
                        .when(!state.busy(), |b| {
                            b.on_click(cx.listener(|ui, _, _, cx| ui.refresh_history_backups(cx)))
                        })
                        .when(state.busy(), |b| b.opacity(0.5)),
                ),
            )
            .child(text(description, 12., p.sub).line_height(px(18.)));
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
            self.t("选择待还原的会话", "Select a session to restore")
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
            "还原前需检查原位置、文件身份与内容。原位置已有文件时不会覆盖。",
            "Check the original location, file identity and contents before restoring. Existing files are never overwritten.",
        );
        let mut body = col()
            .gap(px(8.))
            .p(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .bg(rgb(p.rail))
            .child(
                text(self.t("还原备份", "Restore backup"), 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(guide, 12., p.sub).line_height(px(17.)))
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
                            let state = &mut ui.sessions.recovery;
                            state.menu = !state.menu;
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
            let manifest = item.manifest();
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
                    .font_family("Consolas"),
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
                                    self.t("检查还原条件", "Check restore")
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
                            p.button("backup-manifest", self.t("定位清单", "Show manifest"))
                                .h(px(28.))
                                .on_click(
                                    cx.listener(move |_, _, _, cx| cx.reveal_path(&manifest)),
                                ),
                        )
                        .child(
                            p.button("backup-restore", self.t("确认还原", "Confirm restore"))
                                .h(px(28.))
                                .bg(rgb(p.red))
                                .text_color(rgb(p.on_primary))
                                .when(ready, |b| {
                                    b.on_click(cx.listener(|ui, _, _, cx| {
                                        ui.restore_history(Action::Restore, cx)
                                    }))
                                })
                                .when(!ready, |b| b.opacity(0.45)),
                        ),
                );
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
        panel.child(body.when(state.menu, |body| {
            body.on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.sessions.recovery.close();
                cx.notify();
            }))
        }))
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
        backup_time(item),
        item.record.relative.display()
    )
}
