//! 会话工作台与来源设置分离；正文仅按需读取，不随偏好保存。
mod adapters;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use adapters::codex_goal_row;
mod cache;
pub(crate) mod context_composition;
pub(crate) mod naming;
mod parse;
pub(crate) use parse::assistant_answers;
mod reader;
mod report;
mod resume;
mod usage;
pub(crate) use reader::same_directory;
pub(crate) use resume::{Resume, native_source, valid_id};
pub(crate) use usage::{LinkedSample, linked_sample};
pub(crate) use usage::{Report as DailyReport, today_tokens};
mod controls;
mod recovery;
mod scroll;
mod sidebar;
mod sources;
#[cfg(test)]
mod tests;
mod transcript;
mod view;
mod wsl_sources;

// 仅启用具备受保护归档和无覆盖还原实现的平台。
pub(crate) const ARCHIVE_AVAILABLE: bool = cfg!(any(windows, target_os = "macos"));

use crate::{
    find::Line,
    model::Tool,
    settings::Section,
    workspace::{Page, Workspace},
};
use gpui::{Context, ListState, Pixels, Point, prelude::*};
use reader::Entry;
pub use reader::Sources;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
    time::Duration,
};

const FAVORITE: &str = "Star";

#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub(crate) struct Note {
    generated: naming::Generated,
    alias: String,
    tags: Vec<String>,
    favorite: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Global,
    Project,
    Alias,
    Tags,
    Local,
    Resume,
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Tool,
    Project,
    Menu(u64, Point<Pixels>),
}

#[derive(Default)]
pub struct Sessions {
    naming: naming::State,
    adapter: Option<adapters::Kind>,
    indexed: Option<(Sources, std::time::Instant)>,
    project: Option<u64>,
    scoped: bool,
    tool: Option<Tool>,
    linking: Option<u64>,
    index: Arc<reader::Index>,
    selected: Option<u64>,
    resume_choice: Option<resume::Choice>,
    reporting: bool,
    report: Option<usage::Report>,
    usage: report::UsageState,
    request: Option<Arc<()>>,
    loading_sources: Option<Sources>,
    progress: Option<(usize, usize)>,
    transcript: transcript::Transcript,
    sources: sources::Draft,
    wsl: wsl_sources::State,
    recovery: recovery::State,
    field: Option<Field>,
    global: Line,
    filter: Line,
    expanded_projects: HashSet<u64>,
    project_scroll: gpui::ScrollHandle,
    local: Line,
    resume_query: Line,
    alias: Line,
    tags: Line,
    picker: Option<Picker>,
    favorites: bool,
    batch: bool,
    checked: HashSet<u64>,
    expanded: HashSet<u64>,
    project_collapsed: HashSet<u64>,
    rows: Vec<sidebar::Row>,
    list: Option<ListState>,
    hits: HashMap<u64, String>,
    searching: Option<Arc<()>>,
    partial: bool,
    resize: Option<(f32, f32)>,
    narrow_detail: bool,
}

impl Sessions {
    fn recent(&self, sources: &Sources) -> bool {
        self.indexed
            .as_ref()
            .is_some_and(|(cached, at)| cached == sources && at.elapsed() < Duration::from_secs(60))
    }
    fn invalidate_index(&mut self) {
        self.indexed = None;
        self.index = Default::default();
    }
    pub fn blur(&mut self) {
        // 仅保留条目元数据与已扫描统计缓存用于快速切回，查询、正文、返回目标与进行中请求均失效。
        let index = std::mem::take(&mut self.index);
        let usage = self.usage.on_blur();
        *self = Self {
            index,
            indexed: self.indexed.take(),
            usage,
            recovery: self.recovery.on_blur(),
            ..Self::default()
        };
    }
    pub(crate) fn blur_controls(&mut self) {
        self.picker = None;
        self.field = None;
        self.resize = None;
        self.usage.blur_controls();
    }
    fn begin(&mut self) -> Weak<()> {
        let request = Arc::new(());
        let id = Arc::downgrade(&request);
        self.request = Some(request);
        id
    }
    fn finish(&mut self, id: &Weak<()>) -> bool {
        if id.strong_count() == 0 {
            return false;
        }
        self.request = None;
        self.loading_sources = None;
        true
    }
    fn all(&self) -> impl Iterator<Item = &Entry> {
        self.index.entries.iter().chain(&self.index.related)
    }
    fn entry(&self, id: u64) -> Option<&Entry> {
        self.all().find(|e| e.id == id)
    }
    fn selected(&self) -> Option<&Entry> {
        self.entry(self.selected?)
    }
    fn field_mut(&mut self, field: Field) -> &mut Line {
        match field {
            Field::Global => &mut self.global,
            Field::Project => &mut self.filter,
            Field::Alias => &mut self.alias,
            Field::Tags => &mut self.tags,
            Field::Local => &mut self.local,
            Field::Resume => &mut self.resume_query,
        }
    }
    fn reset_detail(&mut self) {
        self.selected = None;
        self.transcript = Default::default();
        self.close_resume_choice();
        self.local = Default::default();
        self.narrow_detail = false;
    }
}

impl Workspace {
    pub(crate) fn open_history_sources(&mut self, cx: &mut Context<Self>) {
        self.section = Section::Sessions;
        self.navigate(Page::Settings, cx);
    }

    pub fn open_sessions(&mut self, project: Option<u64>, cx: &mut Context<Self>) {
        self.prefs.session_sources.adopt_defaults();
        self.adopt_wsl_history(cx);
        self.navigate(Page::Sessions, cx);
        self.sessions.project = project;
        self.sessions.scoped = project.is_some();
        self.sync_history_project_tree();
        self.sessions.tool = project
            .and_then(|id| self.prefs.project(id))
            .and_then(|p| p.default_app())
            .filter(|t| reader::TOOLS.contains(t));
        self.sessions.field = Some(Field::Global);
        if self
            .sessions
            .indexed
            .as_ref()
            .is_some_and(|(s, _)| s == &sources)
        {
            let fresh = self.sessions.recent(&sources);
            self.change_history_scope(cx);
            self.sessions.field = Some(Field::Global);
            if !fresh {
                self.scan_sessions(true, reader::ScanMode::Fast, cx);
            }
            return;
        }
        let expected = sources;
        let writable = self.workspace_writable();
        let dir = (!expected.empty())
            .then(|| crate::model::data_dir().ok().map(|d| d.join("history-cache")))
            .flatten();
        let Some(dir) = dir else {
            self.scan_sessions(false, reader::ScanMode::Fast, cx);
            return;
        };
        self.agents.clear_history();
        let s = &mut self.sessions;
        s.picker = None;
        s.report = None;
        s.searching = None;
        s.checked.clear();
        s.batch = false;
        s.hits.clear();
        s.partial = false;
        s.reset_detail();
        s.rows.clear();
        s.list = None;
        s.invalidate_index();
        s.progress = None;
        s.loading_sources = Some(expected.clone());
        let request = s.begin();
        cx.notify();
        let loader = cx.background_spawn({
            let expected = expected.clone();
            async move { cache::load_cached(&dir, &expected, writable) }
        });
        cx.spawn(async move |this, cx| {
            let loaded = loader.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.sessions.finish(&request) || expected != ui.prefs.session_sources {
                    return;
                }
                if let Some(cached) = loaded {
                    ui.sessions.progress = None;
                    ui.sessions.index = Arc::new(cached);
                    ui.sessions.indexed = Some((expected, std::time::Instant::now()));
                    ui.change_history_scope(cx);
                    ui.sessions.field = Some(Field::Global);
                    ui.scan_sessions(true, reader::ScanMode::Fast, cx);
                } else {
                    ui.scan_sessions(false, reader::ScanMode::Fast, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn pick_agent_parent(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(project) = self.tab(tab).map(|t| t.project) {
            self.open_sessions(Some(project), cx);
            self.sessions.linking = Some(tab);
            self.sessions.tool = None;
            self.change_history_scope(cx);
        }
    }

    fn in_history_scope(&self, entry: &Entry) -> bool {
        let s = &self.sessions;
        s.adapter.is_none_or(|kind| Some(kind) == entry.adapter)
            && (s.linking.is_none() || entry.adapter.is_none())
            && s.tool
                .is_none_or(|tool| tool == entry.tool && entry.adapter.is_none())
            && (!s.scoped
                || s.project
                    .and_then(|id| self.prefs.project(id))
                    .is_some_and(|p| {
                        entry
                            .cwd
                            .as_deref()
                            .is_some_and(|cwd| same_directory(cwd, &p.path))
                    }))
    }

    fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        let background = self
            .sessions
            .indexed
            .as_ref()
            .is_some_and(|(s, _)| s == &self.prefs.session_sources);
        self.scan_sessions(background, reader::ScanMode::Verify, cx);
    }

    fn scan_sessions(&mut self, background: bool, mode: reader::ScanMode, cx: &mut Context<Self>) {
        let writable = self.workspace_writable();
        let sources = self.prefs.session_sources.clone();
        let s = &mut self.sessions;
        s.picker = None;
        let selected = s.selected;
        let previous = s
            .indexed
            .as_ref()
            .filter(|(cached, _)| cached == &sources)
            .map(|_| s.index.clone());
        if previous.is_none() {
            s.invalidate_index();
            s.usage.reset_cache();
        } else if !background {
            s.usage.reset_cache();
        }
        if !background {
            self.agents.clear_history();
            let s = &mut self.sessions;
            s.report = None;
            s.searching = None;
            s.checked.clear();
            s.batch = false;
            s.hits.clear();
            s.partial = false;
            s.reset_detail();
            s.rows.clear();
            s.list = None;
        }
        let s = &mut self.sessions;
        s.loading_sources = Some(sources.clone());
        let request = s.begin();
        cx.notify();
        if sources.empty() {
            s.request = None;
            s.progress = None;
            return;
        }
        s.progress = Some((0, 0));
        let (send, recv) = async_channel::bounded(2);
        let tool = s.tool;
        let cwd = s
            .project
            .and_then(|id| self.prefs.project(id))
            .map(|p| p.path.clone());
        let current = request.clone();
        let expected = sources.clone();
        let task = cx.background_spawn(async move {
            let mut previewed = previous.is_some() || selected.is_some();
            let mut checked = 0;
            let dir = writable
                .then(crate::model::data_dir)
                .and_then(Result::ok)
                .map(|d| d.join("history-cache"));
            cache::refresh(
                dir.as_deref(),
                &sources,
                previous,
                mode,
                || current.strong_count() != 0,
                |n, total, entries| {
                    if background {
                        return;
                    }
                    if n == 0 || n == total || n % 16 == 0 {
                        let preview = if !previewed && n > 0 && n < total {
                            let snapshot =
                                reader::Index::preview(&entries[checked..], tool, cwd.as_deref());
                            if snapshot.is_none() {
                                checked = entries.len();
                            }
                            snapshot
                        } else {
                            None
                        };
                        let sent = preview.is_some();
                        if send.try_send(((n, total), preview)).is_ok() {
                            previewed |= sent;
                        }
                    }
                },
            )
        });
        cx.spawn(async move |this, cx| {
            while let Ok((progress, preview)) = recv.recv().await {
                if request.strong_count() == 0 {
                    return;
                }
                if this
                    .update(cx, |ui, cx| {
                        ui.sessions.progress = Some(progress);
                        if let Some(index) = preview
                            && !ui.sessions.reporting
                        {
                            ui.sessions.index = Arc::new(index);
                            ui.rebuild_history_rows();
                            if let Some(id) = ui.first_history_row() {
                                ui.preview_session(id, cx);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let index = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.sessions.finish(&request) || expected != ui.prefs.session_sources {
                    return;
                }
                let prev_selected = ui.sessions.selected;
                let old = ui.sessions.selected().map(|e| {
                    (
                        e.file.modified,
                        e.file.size,
                        e.file.file_id,
                        e.message_count,
                        e.record_count,
                        e.updated_ms,
                    )
                });
                ui.sessions.progress = None;
                ui.sessions.index = Arc::new(index);
                ui.sessions.indexed = Some((expected, std::time::Instant::now()));
                let changed = old
                    != ui.sessions.selected().map(|e| {
                        (
                            e.file.modified,
                            e.file.size,
                            e.file.file_id,
                            e.message_count,
                            e.record_count,
                            e.updated_ms,
                        )
                    });
                if ui.sessions.reporting {
                    if !ui
                        .sessions
                        .usage
                        .matches_index(&ui.prefs.session_sources, &ui.sessions.index)
                    {
                        ui.calculate_usage(cx);
                    }
                } else {
                    ui.refresh_history_results(cx);
                    let next = ui
                        .sessions
                        .selected
                        .or(selected)
                        .filter(|id| ui.sessions.rows.iter().any(|r| r.id() == Some(*id)))
                        .or_else(|| ui.first_history_row());
                    if let Some(id) = next
                        && (Some(id) != prev_selected || changed)
                    {
                        ui.preview_session(id, cx);
                        if !background || Some(id) != prev_selected {
                            ui.sessions.narrow_detail = false;
                        }
                    } else if ui.sessions.selected().is_none() {
                        ui.sessions.reset_detail();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn first_history_row(&self) -> Option<u64> {
        self.sessions.rows.iter().find_map(sidebar::Row::id)
    }

    fn refresh_history_results(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.sessions;
        s.searching = None;
        s.hits.clear();
        s.partial = false;
        s.checked.clear();
        let q = s.global.query.trim().to_owned();
        self.rebuild_history_rows();
        cx.notify();
        if q.is_empty() || (self.sessions.progress.is_some() && self.sessions.indexed.is_none()) {
            return;
        }
        let token = Arc::new(());
        let current = Arc::downgrade(&token);
        self.sessions.searching = Some(token);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            if current.strong_count() == 0 {
                return;
            }
            let Ok(entries) = this.update(cx, |ui, _| {
                ui.sessions
                    .all()
                    .filter(|e| ui.in_history_scope(e))
                    .cloned()
                    .collect::<Vec<_>>()
            }) else {
                return;
            };
            let active = current.clone();
            let result = cx
                .background_spawn(async move {
                    reader::search(&entries, &q, || active.strong_count() != 0)
                })
                .await;
            if current.strong_count() == 0 {
                return;
            }
            let _ = this.update(cx, |ui, cx| {
                ui.sessions.searching = None;
                ui.sessions.hits = result.hits;
                ui.sessions.partial = result.partial;
                ui.rebuild_history_rows();
                cx.notify();
            });
        })
        .detach();
    }

    fn change_history_scope(&mut self, cx: &mut Context<Self>) {
        self.agents.clear_history();
        self.sessions.blur_controls();
        self.sessions.reset_detail();
        self.sessions.report = None;
        self.sessions.expanded.clear();
        self.refresh_history_results(cx);
        if let Some(first) = self.first_history_row() {
            self.preview_session(first, cx);
            self.sessions.narrow_detail = false;
        }
    }

    fn preview_session(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(item) = self.sessions.entry(id).cloned() else {
            return;
        };
        self.agents.clear_history();
        let note = self
            .prefs
            .history_notes
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let s = &mut self.sessions;
        s.picker = None;
        s.close_resume_choice();
        s.selected = Some(id);
        s.alias = Line::from_text(note.alias);
        s.tags = Line::from_text(note.tags.join(", "));
        let query = if s.hits.contains_key(&id) {
            s.global.query.trim().to_owned()
        } else {
            String::new()
        };
        s.local = Line::from_text(query.clone());
        self.reveal_history_row(id);
        self.load_transcript(item, cx);
        self.transcript_query(&query, cx);
        cx.notify();
    }
}
