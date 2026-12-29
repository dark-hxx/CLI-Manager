//! 费用与用量统计 V2 面板状态、后台扫描入口、弹窗与键盘路由。
mod aggregate;
mod charts;
mod extract;
mod overview;
mod requests;
mod timing;

use super::{Workspace, reader, usage};
use crate::{
    find::Line, model::Language, pricing::History, settings::mix, style::*, workspace::Page,
};
use aggregate::{Metric, Span, TimeWindow, WindowMode, date_bounds_ms, parse_date};
use charts::ChartPalette;
use extract::{AnalyticsDataset, SourceId};
use gpui::{
    AnyElement, ClipboardItem, Context, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent,
    Pixels, Point, Stateful, anchored, deferred, div, prelude::*, px, rgb,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum UsageTab {
    #[default]
    Overview,
    Requests,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UsageField {
    OverviewModel,
    CustomStart,
    CustomEnd,
    ReqProject,
    ReqStart,
    ReqEnd,
    ReqModel,
    ReqSession,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UsagePicker {
    OverviewSource,
    OverviewProject,
    ReqSource,
}

#[derive(Clone)]
struct ReqDraft {
    source: Option<SourceId>,
    project: Line,
    project_path: Option<PathBuf>,
    model: Line,
    session: Line,
    start: Line,
    end: Line,
}

impl Default for ReqDraft {
    fn default() -> Self {
        let today = jiff::Zoned::now().date();
        let start = today
            .checked_sub(jiff::Span::new().days(29))
            .unwrap_or(today);
        Self {
            source: None,
            project: Line::default(),
            project_path: None,
            model: Line::default(),
            session: Line::default(),
            start: Line::from_text(start.to_string()),
            end: Line::from_text(today.to_string()),
        }
    }
}

/// 会话明细默认行数与每次「显示更多」增加的行数。
const SESSION_ROWS: usize = 10;
const MORE_SESSION_ROWS: usize = 30;

type IndexSig = Vec<(u64, Option<(u64, u64)>, std::time::SystemTime, u64)>;

fn index_signature(index: &reader::Index) -> IndexSig {
    let mut sig: IndexSig = index
        .entries
        .iter()
        .map(|e| (e.id, e.file.file_id, e.file.modified, e.file.size))
        .collect();
    sig.sort_unstable();
    sig
}

pub(super) struct Preview {
    dataset: Arc<AnalyticsDataset>,
    signature: IndexSig,
}

pub(super) fn restore(
    index: &reader::Index,
    projects: &[(PathBuf, String)],
    path: &Path,
    current: impl Fn() -> bool,
) -> Option<Preview> {
    let dataset = extract::restore_dataset(&index.entries, projects, path, current)?;
    // 第三方来源可能另有摘要库或 WAL，文件指纹相同也要在复核后重新提取。
    let signature = if index.entries.iter().any(|e| e.adapter.is_some()) {
        Vec::new()
    } else {
        index_signature(index)
    };
    Some(Preview {
        dataset: Arc::new(dataset),
        signature,
    })
}

#[derive(Default)]
pub(super) struct UsageState {
    tab: UsageTab,
    pub(super) return_page: Option<Page>,
    request: Option<Arc<()>>,
    dataset: Option<Arc<AnalyticsDataset>>,
    dataset_sources: Option<reader::Sources>,
    dataset_sig: IndexSig,
    loading: bool,
    window: TimeWindow,
    source: Option<SourceId>,
    project_path: Option<PathBuf>,
    project_key: Option<String>,
    model: Line,
    model_exact: bool,
    custom_start: Line,
    custom_end: Line,
    metric: Option<Metric>,
    focused_trend_idx: Option<usize>,
    selected: Option<Span>,
    more_sessions: usize,
    req_draft: ReqDraft,
    req_applied: ReqDraft,
    req_advanced: bool,
    req_page: usize,
    req_error: Option<&'static str>,
    field: Option<UsageField>,
    picker: Option<(UsagePicker, Point<Pixels>)>,
    scroll: gpui::ScrollHandle,
}

impl UsageState {
    pub(super) fn show_preview(&mut self, sources: &reader::Sources, preview: Preview) {
        self.dataset = Some(preview.dataset);
        self.dataset_sources = Some(sources.clone());
        self.dataset_sig = preview.signature;
    }

    pub(super) fn showing_dataset(&self, sources: &reader::Sources) -> bool {
        self.dataset_sources.as_ref() == Some(sources) && self.dataset.is_some()
    }

    pub(super) fn blur_controls(&mut self) {
        self.picker = None;
        self.field = None;
    }

    /// 跨页面切换时保留已扫描的统计数据集与筛选状态，仅清理弹窗、焦点与进行中的请求令牌。
    pub(super) fn on_blur(&mut self) -> Self {
        let mut next = Self::default();
        next.tab = self.tab;
        next.dataset = self.dataset.clone();
        next.dataset_sources = self.dataset_sources.clone();
        next.dataset_sig = self.dataset_sig.clone();
        next.window = self.window.clone();
        next.source = self.source;
        next.project_path = self.project_path.clone();
        next.project_key = self.project_key.clone();
        next.model = self.model.clone();
        next.model_exact = self.model_exact;
        next.custom_start = self.custom_start.clone();
        next.custom_end = self.custom_end.clone();
        next.metric = self.metric;
        next.req_draft = self.req_draft.clone();
        next.req_applied = self.req_applied.clone();
        next.req_advanced = self.req_advanced;
        next
    }

    pub(super) fn matches_index(&self, sources: &reader::Sources, index: &reader::Index) -> bool {
        self.dataset.is_some()
            && self.dataset_sources.as_ref() == Some(sources)
            && self.dataset_sig == index_signature(index)
    }

    pub(super) fn reset_cache(&mut self) {
        self.request = None;
        self.dataset = None;
        self.dataset_sources = None;
        self.dataset_sig.clear();
        self.loading = false;
        self.clear_selection();
    }

    fn clear_selection(&mut self) {
        self.focused_trend_idx = None;
        self.selected = None;
        self.more_sessions = 0;
    }

    /// 调整筛选条件；已选时段仍然有效，便于在同一天里逐个项目查看。
    fn refilter(&mut self, change: impl FnOnce(&mut Self)) {
        change(self);
        self.focused_trend_idx = None;
        self.more_sessions = 0;
    }

    fn filtered(&self) -> bool {
        self.source.is_some()
            || self.project_path.is_some()
            || self.project_key.is_some()
            || !self.model.query.trim().is_empty()
    }

    fn sync_custom_lines(&mut self) {
        self.custom_start = Line::from_text(self.window.custom_start.clone());
        self.custom_end = Line::from_text(self.window.custom_end.clone());
    }

    fn field_mut(&mut self, field: UsageField) -> &mut Line {
        match field {
            UsageField::OverviewModel => &mut self.model,
            UsageField::CustomStart => &mut self.custom_start,
            UsageField::CustomEnd => &mut self.custom_end,
            UsageField::ReqProject => &mut self.req_draft.project,
            UsageField::ReqStart => &mut self.req_draft.start,
            UsageField::ReqEnd => &mut self.req_draft.end,
            UsageField::ReqModel => &mut self.req_draft.model,
            UsageField::ReqSession => &mut self.req_draft.session,
        }
    }
}

fn partial(index: &reader::Index, report: &usage::Report) -> bool {
    report.partial
        || report.skipped > 0
        || index
            .stats
            .iter()
            .take(2)
            .any(|s| s.limited || s.unavailable || s.skipped > 0)
}

impl reader::Sources {
    #[cfg(test)]
    pub(crate) fn price_history(&self, current: impl Fn() -> bool) -> History {
        self.price_history_cached(false, current)
    }

    pub(crate) fn price_history_cached(
        &self,
        writable: bool,
        current: impl Fn() -> bool,
    ) -> History {
        let (files, limited) = reader::price_files(self, &current);
        let report = usage::scan_files(
            files.iter().map(|(tool, file)| (*tool, file, None)),
            writable,
            &current,
        );
        if !current() {
            return History {
                partial: true,
                rows: Default::default(),
            };
        }
        History {
            partial: limited || report.partial || report.skipped > 0,
            rows: report.rows,
        }
    }
}

impl Workspace {
    pub(super) fn price_report(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        if let Some(dataset) = self.sessions.usage.dataset.as_ref() {
            let history = History {
                rows: dataset.model_totals.clone(),
                partial: dataset.partial || dataset.skipped > 0,
            };
            self.usage_prices(history, model, cx);
            return;
        }
        if let Some(report) = self.sessions.report.as_ref() {
            let history = History {
                rows: report.rows.clone(),
                partial: partial(&self.sessions.index, report),
            };
            self.usage_prices(history, model, cx);
        }
    }

    pub(crate) fn open_session_usage(&mut self, project: Option<u64>, cx: &mut Context<Self>) {
        self.prefs.session_sources.adopt_defaults();
        self.adopt_wsl_history(cx);
        let already_reporting = self.page == Page::Sessions && self.sessions.reporting;
        let origin = self.page;
        if self.page != Page::Sessions {
            self.navigate(Page::Sessions, cx);
        }
        if !already_reporting {
            self.sessions.usage.return_page = Some(origin);
        }
        self.sessions.close_resume_choice();
        self.agents.clear_history();
        self.sessions.blur_controls();
        self.sessions.reporting = true;
        if let Some(id) = project {
            if let Some(p) = self.prefs.project(id) {
                self.sessions.usage.project_path = Some(p.path.clone());
                self.sessions.usage.project_key = Some(p.name.clone());
                self.sessions.usage.clear_selection();
            }
        } else {
            self.sessions.usage.project_path = None;
            self.sessions.usage.project_key = None;
            self.sessions.usage.clear_selection();
        }
        self.ensure_usage(cx);
        cx.notify();
    }

    fn ensure_usage(&mut self, cx: &mut Context<Self>) {
        let u = &mut self.sessions.usage;
        if u.custom_start.query.is_empty() && u.custom_end.query.is_empty() {
            u.sync_custom_lines();
        }
        if u.loading {
            return;
        }
        let sources = &self.prefs.session_sources;
        let showing = u.showing_dataset(sources);
        if self.sessions.progress.is_some() {
            if !showing && self.workspace_writable() {
                self.preview_during_history_scan(cx);
            }
            return;
        }
        if !self.sessions.recent(sources) {
            self.scan_sessions(showing, cx);
        } else if !self
            .sessions
            .usage
            .matches_index(sources, &self.sessions.index)
        {
            self.calculate_usage(cx);
        }
    }

    // 从正在索引的历史列表切入时，沿用原扫描及其取消令牌，按需补读统计快照。
    fn preview_during_history_scan(&self, cx: &mut Context<Self>) {
        let Some(request) = self.sessions.request.as_ref().map(Arc::downgrade) else {
            return;
        };
        let active = request.clone();
        let sources = self.prefs.session_sources.clone();
        let expected = sources.clone();
        let projects = self.usage_projects();
        let task = cx.background_spawn(async move {
            let dir = crate::model::data_dir().ok()?.join("history-cache");
            let index = super::cache::load(&dir.join("catalog.bin"), &sources)?;
            restore(&index, &projects, &dir.join("events.bin"), || {
                active.strong_count() != 0
            })
        });
        cx.spawn(async move |this, cx| {
            let Some(preview) = task.await else { return };
            let _ = this.update(cx, |ui, cx| {
                if request.strong_count() != 0
                    && ui.sessions.reporting
                    && expected == ui.prefs.session_sources
                    && !ui.sessions.usage.showing_dataset(&expected)
                {
                    ui.sessions.usage.show_preview(&expected, preview);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn show_session_usage(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.sessions.reporting == enabled {
            return;
        }
        self.sessions.close_resume_choice();
        self.agents.clear_history();
        self.sessions.blur_controls();
        if enabled {
            self.sessions.usage.return_page = Some(Page::Sessions);
            self.sessions.reporting = true;
            self.ensure_usage(cx);
        } else {
            self.sessions.reporting = false;
            let target = self.sessions.usage.return_page.take();
            if let Some(page) = target
                && page != Page::Sessions
            {
                self.navigate(page, cx);
                return;
            }
            if self.sessions.progress.is_none() {
                self.sessions.request = None;
                if self.sessions.list.is_none() {
                    self.refresh_history_results(cx);
                    let selected = self
                        .sessions
                        .selected
                        .filter(|id| self.sessions.rows.iter().any(|row| row.id() == Some(*id)));
                    if let Some(id) = selected.or_else(|| self.first_history_row()) {
                        self.preview_session(id, cx);
                    } else {
                        self.sessions.reset_detail();
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn usage_projects(&self) -> Vec<(PathBuf, String)> {
        self.prefs
            .projects
            .iter()
            .map(|p| (p.path.clone(), p.name.clone()))
            .collect()
    }

    pub(super) fn calculate_usage(&mut self, cx: &mut Context<Self>) {
        if self.sessions.index.entries.is_empty() {
            return;
        }
        // 统计与请求日志覆盖全部已索引会话（支持内部来源/项目/模型独立筛选）。
        let index = self.sessions.index.clone();
        let writable = self.workspace_writable();
        let expected_sources = self.prefs.session_sources.clone();
        let expected_sig = index_signature(&self.sessions.index);
        let projects = self.usage_projects();
        let token = Arc::new(());
        let current = Arc::downgrade(&token);
        self.sessions.usage.request = Some(token);
        self.sessions.usage.loading = true;
        let task = cx.background_spawn(async move {
            let cache = writable
                .then(crate::model::data_dir)
                .and_then(Result::ok)
                .map(|d| d.join("history-cache/events.bin"));
            extract::scan_dataset(&index.entries, &projects, cache.as_deref(), || {
                current.strong_count() != 0
            })
        });
        let expected_weak = Arc::downgrade(self.sessions.usage.request.as_ref().unwrap());
        cx.spawn(async move |this, cx| {
            let dataset = task.await;
            let _ = this.update(cx, |ui, cx| {
                if expected_weak.strong_count() == 0 {
                    return;
                }
                ui.sessions.usage.request = None;
                ui.sessions.usage.loading = false;
                ui.sessions.usage.dataset = Some(Arc::new(dataset));
                ui.sessions.usage.dataset_sources = Some(expected_sources);
                ui.sessions.usage.dataset_sig = expected_sig;
                ui.sessions.usage.focused_trend_idx = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn switch_usage_tab(&mut self, tab: UsageTab, cx: &mut Context<Self>) {
        if self.sessions.usage.tab == tab {
            return;
        }
        self.sessions.usage.blur_controls();
        if tab == UsageTab::Requests {
            let lang = self.prefs.lang;
            let u = &mut self.sessions.usage;
            let bounds = u.window.bounds(lang).ok();
            let mut synced = ReqDraft {
                source: u.source,
                project: Line::from_text(u.project_key.clone().unwrap_or_default()),
                project_path: u.project_path.clone(),
                model: Line::from_text(u.model.query.clone()),
                session: u.req_draft.session.clone(),
                start: Line::from_text(
                    bounds
                        .as_ref()
                        .map(|b| b.start_date.to_string())
                        .unwrap_or_else(|| u.req_draft.start.query.clone()),
                ),
                end: Line::from_text(
                    bounds
                        .as_ref()
                        .map(|b| b.end_date.to_string())
                        .unwrap_or_else(|| u.req_draft.end.query.clone()),
                ),
            };
            if synced.start.query.is_empty() || synced.end.query.is_empty() {
                let d = ReqDraft::default();
                synced.start = d.start;
                synced.end = d.end;
            }
            u.req_draft = synced.clone();
            u.req_applied = synced;
            u.req_page = 0;
            u.req_error = None;
        }
        let u = &mut self.sessions.usage;
        u.tab = tab;
        u.focused_trend_idx = None;
        u.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// 趋势图悬停取值。相邻两列的离开与进入事件次序不定，离开时只清除自己。
    fn hover_usage_trend(&mut self, index: usize, over: bool, cx: &mut Context<Self>) {
        let focus = &mut self.sessions.usage.focused_trend_idx;
        let next = if over {
            Some(index)
        } else {
            focus.filter(|i| *i != index)
        };
        if *focus != next {
            *focus = next;
            cx.notify();
        }
    }

    fn set_usage_window_mode(&mut self, mode: WindowMode, cx: &mut Context<Self>) {
        let u = &mut self.sessions.usage;
        u.window.mode = mode;
        if mode == WindowMode::Custom {
            u.sync_custom_lines();
        }
        u.clear_selection();
        cx.notify();
    }

    fn step_usage_window(&mut self, delta: i32, cx: &mut Context<Self>) {
        let u = &mut self.sessions.usage;
        u.window.step(delta);
        u.clear_selection();
        cx.notify();
    }

    /// 点选趋势图或热力图上的时段，下方明细只看这一段；再点一次恢复整个窗口。
    fn select_usage_span(&mut self, span: Span, cx: &mut Context<Self>) {
        let u = &mut self.sessions.usage;
        u.selected = (u.selected != Some(span)).then_some(span);
        u.more_sessions = 0;
        cx.notify();
    }

    fn open_usage_session(&mut self, entry_id: u64, cx: &mut Context<Self>) {
        let Some(target) = self.sessions.entry(entry_id).cloned() else {
            if self.sessions.progress.is_some() {
                self.show(
                    self.t(
                        "正在核对本地历史，请稍后打开会话",
                        "Checking local history. Try opening the session again shortly.",
                    ),
                    cx,
                );
            }
            return;
        };
        self.sessions.reporting = false;
        self.sessions.usage.return_page = None;
        self.sessions.usage.blur_controls();
        // 若当前历史筛选会隐藏目标会话，先放宽限制以保证立即定位。
        if !self.in_history_scope(&target) {
            self.sessions.scoped = false;
            self.sessions.project = None;
            self.sessions.tool = None;
            self.sessions.adapter = None;
        }
        if !self.sessions.global.query.trim().is_empty() {
            self.sessions.global = Line::default();
        }
        if self.sessions.favorites
            && !self
                .prefs
                .history_notes
                .get(&entry_id)
                .is_some_and(|n| n.favorite)
        {
            self.sessions.favorites = false;
        }
        self.rebuild_history_rows();
        self.select_history(entry_id, cx);
    }

    fn apply_req_filters(&mut self, cx: &mut Context<Self>) {
        let lang = self.prefs.lang;
        let u = &mut self.sessions.usage;
        let Some(s) = parse_date(&u.req_draft.start.query) else {
            u.req_error = Some(lang.t(
                "开始日期格式无效（YYYY-MM-DD）",
                "Invalid start date (YYYY-MM-DD)",
            ));
            cx.notify();
            return;
        };
        let Some(e) = parse_date(&u.req_draft.end.query) else {
            u.req_error = Some(lang.t(
                "结束日期格式无效（YYYY-MM-DD）",
                "Invalid end date (YYYY-MM-DD)",
            ));
            cx.notify();
            return;
        };
        if e < s {
            u.req_error = Some(lang.t(
                "结束日期不能早于开始日期",
                "End date cannot precede start date",
            ));
            cx.notify();
            return;
        }
        u.req_error = None;
        u.req_applied = u.req_draft.clone();
        u.req_page = 0;
        cx.notify();
    }

    fn reset_req_filters(&mut self, cx: &mut Context<Self>) {
        let d = ReqDraft::default();
        let u = &mut self.sessions.usage;
        u.req_draft = d.clone();
        u.req_applied = d;
        u.req_page = 0;
        u.req_error = None;
        u.field = None;
        cx.notify();
    }

    fn set_req_preset_days(&mut self, days: i64, cx: &mut Context<Self>) {
        let today = jiff::Zoned::now().date();
        let start = today
            .checked_sub(jiff::Span::new().days((days - 1).max(0)))
            .unwrap_or(today);
        let u = &mut self.sessions.usage;
        u.req_draft.start = Line::from_text(start.to_string());
        u.req_draft.end = Line::from_text(today.to_string());
        self.apply_req_filters(cx);
    }

    fn resolved_req_bounds(&self) -> (i64, i64) {
        let d = &self.sessions.usage.req_applied;
        if let (Some(s), Some(e)) = (parse_date(&d.start.query), parse_date(&d.end.query))
            && e >= s
            && let Some(bounds) = date_bounds_ms(s, e)
        {
            return bounds;
        }
        let today = jiff::Zoned::now().date();
        let start = today
            .checked_sub(jiff::Span::new().days(29))
            .unwrap_or(today);
        date_bounds_ms(start, today).unwrap_or((0, i64::MAX))
    }

    fn usage_input_box(
        &self,
        id: &'static str,
        field: UsageField,
        placeholder: &'static str,
        width_px: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let u = &self.sessions.usage;
        let active = u.field == Some(field);
        let line = match field {
            UsageField::OverviewModel => &u.model,
            UsageField::CustomStart => &u.custom_start,
            UsageField::CustomEnd => &u.custom_end,
            UsageField::ReqProject => &u.req_draft.project,
            UsageField::ReqStart => &u.req_draft.start,
            UsageField::ReqEnd => &u.req_draft.end,
            UsageField::ReqModel => &u.req_draft.model,
            UsageField::ReqSession => &u.req_draft.session,
        };
        let empty = line.query.is_empty();
        // 日期必须成对有效，不提供单独清空。
        let date = matches!(
            field,
            UsageField::CustomStart
                | UsageField::CustomEnd
                | UsageField::ReqStart
                | UsageField::ReqEnd
        );

        row()
            .id(id)
            .h(px(30.))
            .w(px(width_px))
            .flex_none()
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(rgb(cp.card))
            .border_1()
            .border_color(if active { rgb(cp.blue) } else { cp.border })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.sessions.usage.picker = None;
                    ui.sessions.usage.field = Some(field);
                    if !active {
                        ui.sessions.usage.field_mut(field).press(e.position);
                    }
                    cx.notify();
                }),
            )
            .when(!date, |r| r.child(icon(SEARCH, 12., p.muted).flex_none()))
            .child(if active {
                self.line_field(line, placeholder, p, cx)
                    .h(px(26.))
                    .px_0()
                    .border_0()
                    .rounded_none()
                    .bg(rgb(cp.card))
            } else {
                let (value, color) = if empty {
                    (placeholder, p.muted)
                } else {
                    (line.query.as_str(), p.text)
                };
                text(value, 13., color).flex_1().min_w_0().truncate()
            })
            .when(!empty && !date, |r| {
                r.child(
                    div()
                        .id((id, 1usize))
                        .flex_none()
                        .cursor_pointer()
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            *ui.sessions.usage.field_mut(field) = Line::default();
                            ui.sync_usage_field_edit(field);
                            cx.notify();
                        }))
                        .child(icon(CROSS, 11., p.muted)),
                )
            })
    }

    pub(super) fn usage_report_insert(&mut self, value: &str, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.sessions.usage.field else {
            return false;
        };
        let limit = match field {
            UsageField::CustomStart
            | UsageField::CustomEnd
            | UsageField::ReqStart
            | UsageField::ReqEnd => 16,
            _ => 160,
        };
        self.sessions.usage.field_mut(field).insert(value, limit);
        self.sync_usage_field_edit(field);
        cx.notify();
        true
    }

    fn sync_usage_field_edit(&mut self, field: UsageField) {
        let u = &mut self.sessions.usage;
        match field {
            UsageField::CustomStart => u.window.custom_start = u.custom_start.query.clone(),
            UsageField::CustomEnd => u.window.custom_end = u.custom_end.query.clone(),
            UsageField::ReqProject => u.req_draft.project_path = None,
            UsageField::OverviewModel => u.refilter(|u| u.model_exact = false),
            _ => {}
        }
    }

    pub(super) fn usage_report_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let name = key.key.as_str();
        let ctrl = key.modifiers.control;
        if name == "escape" {
            if self.sessions.usage.picker.is_some() {
                self.sessions.usage.picker = None;
            } else if self.sessions.usage.field.is_some() {
                self.sessions.usage.field = None;
            } else {
                self.show_session_usage(false, cx);
            }
            cx.notify();
            return true;
        }
        let Some(field) = self.sessions.usage.field else {
            return name == "enter";
        };
        match name {
            "enter" => {
                if matches!(
                    field,
                    UsageField::ReqProject
                        | UsageField::ReqStart
                        | UsageField::ReqEnd
                        | UsageField::ReqModel
                        | UsageField::ReqSession
                ) {
                    self.apply_req_filters(cx);
                } else {
                    self.sessions.usage.field = None;
                }
            }
            "a" if ctrl => self.sessions.usage.field_mut(field).select_all(),
            "v" if ctrl => {
                if let Some(value) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.usage_report_insert(&value, cx);
                }
            }
            "c" | "x" if ctrl => {
                let line = self.sessions.usage.field_mut(field);
                if !line.query.is_empty() {
                    let copied = if line.selected() {
                        line.selected_text()
                    } else {
                        &line.query
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.to_owned()));
                    if name == "x" && line.selected() {
                        line.edit("delete");
                        self.sync_usage_field_edit(field);
                    }
                }
            }
            "backspace" | "delete" | "home" | "end" | "left" | "right" => {
                self.sessions.usage.field_mut(field).edit(name);
                if matches!(name, "backspace" | "delete") {
                    self.sync_usage_field_edit(field);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn usage_report_page(
        &self,
        p: Theme,
        width: f32,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let cp = ChartPalette::from_theme(p);
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;

        let bounds_res = u.window.bounds(lang);
        let dataset = u
            .dataset
            .as_ref()
            .filter(|_| u.dataset_sources.as_ref() == Some(&self.prefs.session_sources));
        let overview = dataset.and_then(|ds| {
            bounds_res.as_ref().ok().map(|b| {
                aggregate::build_overview(
                    ds,
                    &aggregate::OverviewFilter {
                        source: u.source,
                        project_path: u.project_path.clone(),
                        project_key: u.project_key.clone(),
                        model_query: u.model.query.clone(),
                        model_exact: u.model_exact,
                        previous: u.window.previous(b, &jiff::Zoned::now()),
                        selected: u.selected,
                        metric: u.metric,
                        bounds: b.clone(),
                    },
                    &self.prefs.pricing,
                    lang,
                )
            })
        });
        let unpriced_count = overview.as_ref().map_or(0, |ov| ov.unpriced_models.len());

        // 窄窗口下按钮只留图标。
        let compact = width < 900.;
        let busy = self.sessions.progress.is_some() || u.loading;
        let tool = |id: &'static str| {
            row()
                .id(id)
                .h(px(30.))
                .gap(px(6.))
                .flex_none()
                .justify_center()
                .rounded(px(8.))
                .cursor_pointer()
                .bg(rgb(cp.card))
                .border_1()
                .border_color(cp.border)
                .hover(move |s| s.bg(rgb(cp.hover)))
                .map(|d| if compact { d.w(px(30.)) } else { d.px(px(10.)) })
        };

        // 顶栏：返回、标题、未定价提醒 | 标签切换、模型价格、刷新。时间范围在概览的筛选条上。
        let header_row = row()
            .w_full()
            .h(px(50.))
            .px(px(20.))
            .gap(px(10.))
            .flex_none()
            .border_b_1()
            .border_color(cp.divider)
            .child(
                tool("back-history")
                    .tooltip(p.tip(self.t("返回", "Back")))
                    .child(icon(BACK, 13., p.sub))
                    .when(!compact, |d| {
                        d.child(
                            text(self.t("返回", "Back"), 12., p.text)
                                .font_weight(FontWeight::MEDIUM),
                        )
                    })
                    .on_click(cx.listener(|ui, _, _, cx| ui.show_session_usage(false, cx))),
            )
            .child(
                text(
                    self.t("费用与用量统计", "Usage & Cost Analytics"),
                    17.,
                    p.text,
                )
                .font_weight(FontWeight::BOLD)
                .min_w_0()
                .truncate(),
            )
            .when(unpriced_count > 0, |r| {
                r.child(
                    row()
                        .id("usage-unpriced-pill")
                        .px(px(8.))
                        .py(px(3.))
                        .gap(px(5.))
                        .flex_none()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(charts::color_alpha(
                            cp.rose,
                            if cp.light { 0x10 } else { 0x1c },
                        ))
                        .hover(move |s| s.bg(charts::color_alpha(cp.rose, 0x2c)))
                        .tooltip(p.tip(self.t(
                            "补全单价后才会计入估算费用",
                            "Add rates to include these models in the estimate",
                        )))
                        .on_click(cx.listener(|ui, _, _, cx| ui.price_report(None, cx)))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(cp.rose)))
                        .child(
                            text(
                                match (lang == Language::Chinese, compact) {
                                    (true, false) => format!("{unpriced_count} 项未定价 · 补全"),
                                    (true, true) => format!("{unpriced_count} 项未定价"),
                                    (false, false) => format!("{unpriced_count} unpriced · Fix"),
                                    (false, true) => format!("{unpriced_count} unpriced"),
                                },
                                11.,
                                cp.rose,
                            )
                            .font_weight(FontWeight::MEDIUM),
                        ),
                )
            })
            .when(compact && busy && dataset.is_some(), |r| {
                r.child(text(self.t("同步中…", "Syncing…"), 11., cp.blue).flex_none())
            })
            .child(div().flex_1().min_w_0())
            .child(
                row()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(rgb(cp.slot))
                    .flex_none()
                    .children(
                        [
                            (UsageTab::Overview, self.t("用量概览", "Overview")),
                            (UsageTab::Requests, self.t("请求日志", "Request logs")),
                        ]
                        .into_iter()
                        .map(|(tab, label)| {
                            let on = u.tab == tab;
                            row()
                                .id(if tab == UsageTab::Overview {
                                    "usage-tab-overview"
                                } else {
                                    "usage-tab-requests"
                                })
                                .h(px(26.))
                                .px(px(12.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .when(on, |d| d.bg(rgb(cp.pill)).shadow_sm())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.switch_usage_tab(tab, cx);
                                }))
                                .child(
                                    text(label, 12., if on { p.text } else { p.sub }).font_weight(
                                        if on {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        },
                                    ),
                                )
                        }),
                    ),
            )
            .child(
                tool("usage-open-pricing")
                    .tooltip(p.tip(self.t("维护模型单价", "Edit model rates")))
                    .child(icon(PEN, 12., p.sub))
                    .when(!compact, |d| {
                        d.child(
                            text(self.t("模型价格", "Pricing"), 12., p.text)
                                .font_weight(FontWeight::MEDIUM),
                        )
                    })
                    .on_click(cx.listener(|ui, _, _, cx| ui.price_report(None, cx))),
            )
            .child(
                tool("usage-refresh")
                    .tooltip(
                        p.tip(match &u.dataset {
                            _ if busy => self
                                .t("正在同步本地历史", "Syncing local history")
                                .to_owned(),
                            Some(ds) => format!(
                                "{}\n{} {}",
                                self.t("重新扫描本地历史", "Rescan local history"),
                                self.t("更新于", "Updated"),
                                aggregate::format_hhmm(&ds.scanned_at)
                            ),
                            None => self
                                .t("重新扫描本地历史", "Rescan local history")
                                .to_owned(),
                        }),
                    )
                    .child(icon(REFRESH, 13., if busy { cp.blue } else { p.sub }))
                    .when(busy && !compact, |d| {
                        d.child(text(self.t("同步中…", "Syncing…"), 11., cp.blue))
                    })
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if ui.sessions.progress.is_none() && !ui.sessions.usage.loading {
                            ui.sessions.usage.dataset_sig.clear();
                            ui.scan_sessions(ui.sessions.usage.dataset.is_some(), cx);
                        }
                    })),
            );

        let body = if let Some(ds) = dataset {
            match u.tab {
                UsageTab::Overview => self.usage_overview_body(
                    ds,
                    overview.as_ref(),
                    bounds_res.err(),
                    width,
                    cp,
                    p,
                    cx,
                ),
                UsageTab::Requests => self.usage_requests_body(ds, width, cp, p, cx),
            }
        } else if let Some((done, total)) = self.sessions.progress {
            if total == 0 {
                col().p(px(20.)).child(text(
                    self.t("正在同步本地历史…", "Syncing local history…"),
                    12.,
                    p.muted,
                ))
            } else {
                let label = self.t("正在建立历史索引…", "Indexing history…");
                self.usage_centered_state(
                    format!("{label} {done} / {total}"),
                    self.t(
                        "索引完成后自动汇总费用与请求日志。",
                        "Analytics will load automatically once indexing finishes.",
                    ),
                    p,
                    cp,
                )
            }
        } else if self.sessions.index.entries.is_empty() {
            self.usage_centered_state(
                self.t("暂无本地历史记录", "No local history records"),
                self.t(
                    "请在「设置 → 历史会话」中启用 Codex、Claude Code 或其他 CLI 来源。",
                    "Enable Codex, Claude Code, or other sources in History settings.",
                ),
                p,
                cp,
            )
        } else {
            self.usage_centered_state(
                self.t(
                    "正在扫描事件级用量与请求记录…",
                    "Scanning event-level usage and request logs…",
                ),
                self.t(
                    "按真实日志计数，不从正文长度推测 Token。",
                    "Using verified usage records only.",
                ),
                p,
                cp,
            )
        };

        div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(cp.canvas))
            .flex()
            .flex_col()
            .child(header_row)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        col()
                            .id("usage-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&u.scroll)
                            .child(body),
                    )
                    .child(scroll_hint(&u.scroll, p)),
            )
            .children(self.usage_report_popup(p, cp, height, cx))
    }

    fn usage_centered_state(
        &self,
        title: impl Into<String>,
        subtitle: &'static str,
        p: Theme,
        cp: ChartPalette,
    ) -> Div {
        col()
            .w_full()
            .h(px(360.))
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(
                cp.card()
                    .p(px(24.))
                    .items_center()
                    .gap(px(8.))
                    .child(text(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(subtitle, 12., p.sub)),
            )
    }

    fn usage_report_popup(
        &self,
        p: Theme,
        cp: ChartPalette,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (picker, at) = self.sessions.usage.picker?;
        let lang = self.prefs.lang;
        let mut menu = col()
            .id("usage-popup")
            .occlude()
            .w(px(if picker == UsagePicker::OverviewProject {
                280.
            } else {
                196.
            }))
            .max_h((height - px(80.)).min(px(340.)))
            .overflow_y_scroll()
            .p(px(5.))
            .gap(px(2.))
            .rounded(px(10.))
            .bg(rgb(cp.card))
            .border_1()
            .border_color(cp.border)
            .shadow(p.menu_shadows());

        let item = |id: (&'static str, usize), label: String, selected: bool| {
            row()
                .id(id)
                .h(px(30.))
                .px(px(9.))
                .rounded(px(7.))
                .cursor_pointer()
                .bg(rgb(if selected {
                    mix(cp.card, cp.blue, 12)
                } else {
                    cp.card
                }))
                .hover(move |s| s.bg(rgb(cp.hover)))
                .child(
                    text(label, 12., if selected { cp.blue } else { p.text })
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
        };

        match picker {
            UsagePicker::OverviewSource | UsagePicker::ReqSource => {
                let is_req = picker == UsagePicker::ReqSource;
                let current = if is_req {
                    self.sessions.usage.req_draft.source
                } else {
                    self.sessions.usage.source
                };
                menu = menu.child(
                    item(
                        ("usage-src", 0),
                        self.t("全部来源", "All sources").into(),
                        current.is_none(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if is_req {
                            ui.sessions.usage.req_draft.source = None;
                        } else {
                            ui.sessions.usage.refilter(|u| u.source = None);
                        }
                        ui.sessions.usage.picker = None;
                        cx.notify();
                    })),
                );
                for (i, src) in SourceId::FILTER_OPTIONS.into_iter().enumerate() {
                    menu = menu.child(
                        item(
                            ("usage-src", i + 1),
                            src.label(lang).into(),
                            current == Some(src),
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if is_req {
                                ui.sessions.usage.req_draft.source = Some(src);
                            } else {
                                ui.sessions.usage.refilter(|u| u.source = Some(src));
                            }
                            ui.sessions.usage.picker = None;
                            cx.notify();
                        })),
                    );
                }
            }
            UsagePicker::OverviewProject => {
                let u = &self.sessions.usage;
                menu = menu.child(
                    item(
                        ("usage-proj", 0),
                        self.t("全部项目", "All projects").into(),
                        u.project_path.is_none() && u.project_key.is_none(),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.sessions.usage.refilter(|u| {
                            u.project_path = None;
                            u.project_key = None;
                        });
                        ui.sessions.usage.picker = None;
                        cx.notify();
                    })),
                );
                let mut idx = 1usize;
                for proj in &self.prefs.projects {
                    let selected = u.project_path.as_ref() == Some(&proj.path);
                    let p_path = proj.path.clone();
                    let p_name = proj.name.clone();
                    menu = menu.child(
                        item(("usage-proj", idx), proj.name.clone(), selected).on_click(
                            cx.listener(move |ui, _, _, cx| {
                                ui.sessions.usage.refilter(|u| {
                                    u.project_path = Some(p_path.clone());
                                    u.project_key = Some(p_name.clone());
                                });
                                ui.sessions.usage.picker = None;
                                cx.notify();
                            }),
                        ),
                    );
                    idx += 1;
                }
            }
        }

        Some(
            deferred(
                div()
                    .id("usage-popup-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|ui, _, _, cx| {
                            ui.sessions.usage.picker = None;
                            cx.notify();
                        }),
                    )
                    .child(anchored().position(at).snap_to_window().child(menu)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn restart_previews_only_matching_snapshots_then_revalidates() -> anyhow::Result<()> {
        use crate::{model::Tool, session_history::cache};
        use std::fs;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("logs");
        fs::create_dir(&root)?;
        let catalog = tmp.path().join("catalog.bin");
        let events = tmp.path().join("events.bin");
        let mut sources = reader::Sources::default();
        sources.set(Tool::Codex, Some(root.clone()));
        let parent = "12345678-abcd-4000-8181-0123456789ab";
        let child = "12345678-abcd-4000-8181-0123456789ac";
        for id in [parent, child] {
            let mut meta = serde_json::json!({"id":id,"cwd":root});
            if id == child {
                meta["source"] =
                    serde_json::json!({"subagent":{"thread_spawn":{"parent_thread_id":parent}}});
            }
            let log = [
                serde_json::json!({"type":"session_meta","payload":meta}).to_string(),
                r#"{"type":"event_msg","payload":{"type":"user_message","message":"fixture"}}"#.into(),
                r#"{"timestamp":"2026-12-20T08:00:04Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":4,"output_tokens":1}}}}"#.into(),
            ].join("\n");
            fs::write(root.join(format!("rollout-{id}.jsonl")), log)?;
        }
        let original = cache::refresh(
            Some(&catalog),
            &sources,
            None,
            || true,
            |_| panic!("cold"),
            |_, _, _| {},
        );
        assert_eq!((original.entries.len(), original.related.len()), (1, 1));
        let first = extract::scan_dataset(&original.entries, &[], Some(&events), || true);
        let bytes = fs::read(&events)?;
        assert!(restore(&original, &[], &events, || false).is_none());
        let mut mismatch = original.clone();
        mismatch.entries[0].file.size += 1;
        assert!(restore(&mismatch, &[], &events, || true).is_none());
        mismatch.entries[0].file = original.entries[0].file.clone();
        mismatch.entries[0].file.file_id = None;
        assert!(restore(&mismatch, &[], &events, || true).is_none());

        // 即使原件已不在，首屏也能恢复上次结果。复核后必须撤下过期会话。
        fs::rename(&root, tmp.path().join("offline"))?;
        let mut usage = UsageState::default();
        let verified = cache::refresh(
            Some(&catalog),
            &sources,
            None,
            || true,
            |index| {
                assert_eq!((index.entries.len(), index.related.len()), (1, 1));
                let preview =
                    restore(index, &[(root.clone(), "renamed".into())], &events, || true).unwrap();
                assert_eq!(preview.dataset.model_totals, first.model_totals);
                assert_eq!(preview.dataset.events[0].project_key, "renamed");
                assert_eq!(preview.dataset.sessions[0].total_tokens, 5);
                usage.show_preview(&sources, preview);
            },
            |_, _, _| {},
        );
        assert!(usage.matches_index(&sources, &original));
        assert!(!usage.matches_index(&reader::Sources::default(), &original));
        assert!(verified.entries.is_empty());
        assert!(!usage.matches_index(&sources, &verified));
        assert_eq!(fs::read(&events)?, bytes);
        fs::write(&events, b"corrupt")?;
        assert!(restore(&original, &[], &events, || true).is_none());
        Ok(())
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn mixed_preview_never_replaces_adapter_scan() -> anyhow::Result<()> {
        use crate::{model::Tool, session_history::adapters::Kind};
        use std::fs;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let dir = root.join("tmp/hash/chats");
        fs::create_dir_all(&dir)?;
        let events = root.join("events.bin");
        let gemini = dir.join("session-x.json");
        fs::write(
            &gemini,
            r#"{"sessionId":"x","messages":[{"type":"user","content":"hello"},{"type":"gemini","content":"reply","model":"gemini-2.5-pro","timestamp":"2026-12-23T12:00:00Z","tokens":{"input":500,"output":120,"cached":200}}]}"#,
        )?;
        fs::write(
            root.join("claude.jsonl"),
            r#"{"type":"user","message":{"role":"user","content":"hello"}}"#,
        )?;
        let mut sources = reader::Sources::default();
        sources.set(Tool::Claude, Some(root.to_owned()));
        sources.set_extra(Kind::Gemini, Some(root.to_owned()));
        let index = reader::scan(&sources, None, || true);
        assert_eq!(index.entries.len(), 2);
        let scan = || extract::scan_dataset(&index.entries, &[], Some(&events), || true);
        let first = scan();
        let bytes = fs::read(&events)?;
        assert_eq!(scan().model_totals, first.model_totals);
        assert_eq!(fs::read(&events)?, bytes);
        fs::remove_file(gemini)?;
        let preview = restore(&index, &[], &events, || true).unwrap();
        assert_eq!(preview.dataset.sessions.len(), 2);
        assert_eq!(preview.dataset.events[0].tokens, [300, 120, 200, 0]);
        let mut usage = UsageState::default();
        usage.show_preview(&sources, preview);
        assert!(!usage.matches_index(&sources, &index));
        assert!(scan().events.is_empty());
        Ok(())
    }

    #[test]
    fn blur_preserves_usage_dataset_and_tracks_index_signature() {
        let sources = reader::Sources::default();
        let mut index = reader::Index::default();
        let sig = index_signature(&index);

        let mut usage = UsageState {
            tab: UsageTab::Requests,
            return_page: Some(Page::Desk),
            request: Some(Arc::new(())),
            dataset: Some(Arc::new(AnalyticsDataset::default())),
            dataset_sources: Some(sources.clone()),
            dataset_sig: sig,
            loading: true,
            metric: Some(Metric::Tokens),
            selected: Some((1, 2)),
            ..Default::default()
        };
        let weak = Arc::downgrade(usage.request.as_ref().unwrap());
        assert!(usage.matches_index(&sources, &index));

        let kept = usage.on_blur();
        drop(usage);
        assert_eq!(weak.strong_count(), 0);
        assert!(kept.return_page.is_none());
        assert!(!kept.loading);
        assert_eq!(kept.tab, UsageTab::Requests);
        assert_eq!(kept.metric, Some(Metric::Tokens));
        assert!(kept.selected.is_none());
        assert!(kept.matches_index(&sources, &index));

        // 索引新增文件后指纹不再匹配，触发后台增量重算。
        index.entries.push(reader::Entry {
            adapter: None,
            id: 42,
            tool: crate::model::Tool::Codex,
            title: "new".into(),
            when: String::new(),
            cwd: None,
            native_id: None,
            parent_id: None,
            root_id: None,
            agent_count: 0,
            message_count: 1,
            partial: false,
            spans: Arc::from([]),
            native_source: true,
            root: PathBuf::new(),
            file: reader::Candidate {
                path: PathBuf::new(),
                file_id: None,
                modified: std::time::UNIX_EPOCH,
                size: 12,
            },
        });
        assert!(!kept.matches_index(&sources, &index));
    }
}
