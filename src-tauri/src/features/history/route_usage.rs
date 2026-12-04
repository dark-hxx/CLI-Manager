use super::{
    build_history_stats_response, calculate_usage_cost, history_stats_total_tokens,
    reprice_usage_stats, session_matches_project_path, HistorySessionSummary,
    HistoryStatsDataQuality, HistoryStatsModelItem, HistoryStatsResponse, HistoryStatsSessionFact,
    HistoryStatsSourceItem, SessionFileRef, StatsTimeBounds, UsageStatsScan, UsageTokenScan,
};
use crate::usage::RouteUsageRecord;
use sqlx::Row;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

const ROUTE_MATCH_TOLERANCE_MS: i64 = 120_000;

#[cfg(test)]
#[path = "tests/route_scope.rs"]
mod route_scope_tests;

fn completion_time(record: &RouteUsageRecord) -> i64 {
    record.completed_at_ms.unwrap_or(record.timestamp_ms)
}

// 路由按开始时间入选，按完成时间匹配会话事实，两个时间可能跨天。
#[derive(Default)]
pub(super) struct StatsRouteScope {
    records: Vec<RouteUsageRecord>,
    by_session: HashMap<String, HashMap<String, Vec<usize>>>,
    project_candidates: HashSet<String>,
    project_members: HashSet<String>,
}

impl StatsRouteScope {
    pub(super) async fn load(
        bounds: StatsTimeBounds,
        source_filter: Option<&str>,
        target_project: Option<&str>,
    ) -> Result<Self, String> {
        let records =
            crate::usage::load_route_usage_records(bounds.start_at, bounds.end_at).await?;
        Ok(Self::from_records(records, source_filter, target_project))
    }

    pub(super) fn from_records(
        mut records: Vec<RouteUsageRecord>,
        source_filter: Option<&str>,
        target_project: Option<&str>,
    ) -> Self {
        records.retain(|record| {
            source_filter.is_none_or(|source| source == record.source)
                && target_project
                    .is_none_or(|project| record.project_key.as_deref() == Some(project))
                && matches!(record.usage_status.as_str(), "complete" | "partial")
        });
        let mut scope = Self {
            records,
            ..Default::default()
        };
        for (index, record) in scope.records.iter().enumerate() {
            if let Some(id) = record.session_id.as_deref() {
                scope.project_candidates.insert(id.to_owned());
                if !id.trim().is_empty() {
                    scope
                        .by_session
                        .entry(record.source.clone())
                        .or_default()
                        .entry(id.to_owned())
                        .or_default()
                        .push(index);
                }
            }
        }
        for sessions in scope.by_session.values_mut() {
            for indices in sessions.values_mut() {
                indices.sort_unstable_by_key(|&index| completion_time(&scope.records[index]));
            }
        }
        scope
    }

    fn session_indices(&self, source: &str, session_id: &str) -> &[usize] {
        self.by_session
            .get(source)
            .and_then(|sessions| sessions.get(session_id))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn has_match_candidates(&self, source: &str, session_id: &str) -> bool {
        !self.session_indices(source, session_id).is_empty()
    }

    // 合并请求日期和该会话的去重窗口；不读取路由开始与完成之间跨天的空档。
    pub(super) fn read_windows(
        &self,
        source: &str,
        session_id: &str,
        bounds: StatsTimeBounds,
    ) -> Vec<(i64, i64)> {
        let indices = self.session_indices(source, session_id);
        let route_window = |&i: &usize| {
            let at = completion_time(&self.records[i]);
            (
                at.saturating_sub(ROUTE_MATCH_TOLERANCE_MS),
                at.saturating_add(ROUTE_MATCH_TOLERANCE_MS),
            )
        };
        let split = indices.partition_point(|i| route_window(i).0 < bounds.start_at);
        let windows = indices[..split]
            .iter()
            .map(route_window)
            .chain(std::iter::once((bounds.start_at, bounds.end_at)))
            .chain(indices[split..].iter().map(route_window));
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (start, end) in windows {
            if let Some(last) = merged.last_mut() {
                if start <= last.1.saturating_add(1) {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        merged
    }

    fn matching_indices(&self, source: &str, session_id: &str, at: i64) -> &[usize] {
        let indices = self.session_indices(source, session_id);
        let min = at.saturating_sub(ROUTE_MATCH_TOLERANCE_MS);
        let max = at.saturating_add(ROUTE_MATCH_TOLERANCE_MS);
        let start = indices.partition_point(|&i| completion_time(&self.records[i]) < min);
        let end = indices.partition_point(|&i| completion_time(&self.records[i]) <= max);
        &indices[start..end]
    }

    pub(super) fn needs_exact(&self, source: &str, session_id: &str, at: i64) -> bool {
        !self.matching_indices(source, session_id, at).is_empty()
    }

    pub(super) fn needs_project_membership(&self, id: &str, paths: &[String]) -> bool {
        !paths.is_empty() && self.project_candidates.contains(id)
    }

    pub(super) fn note_project_session(
        &mut self,
        summary: &HistorySessionSummary,
        paths: &[String],
    ) {
        if !self.needs_project_membership(&summary.session_id, paths) {
            return;
        }
        let file = SessionFileRef {
            source: summary.source.clone(),
            project_key: summary.project_key.clone(),
            path: PathBuf::from(&summary.file_path),
        };
        if paths
            .iter()
            .any(|path| session_matches_project_path(&file, path))
        {
            self.project_candidates.remove(&summary.session_id);
            self.project_members.insert(summary.session_id.clone());
        }
    }

    fn belongs_to_project(&self, index: usize, paths: &[String]) -> bool {
        paths.is_empty()
            || self.records[index]
                .session_id
                .as_ref()
                .is_some_and(|id| self.project_members.contains(id))
    }
}

// 按时间与来源查询用量记录质量计数，不按项目或来源实例过滤。
pub(super) async fn load_history_stats_data_quality(
    bounds: StatsTimeBounds,
    source_filter: Option<&str>,
) -> Result<HistoryStatsDataQuality, String> {
    let mut connection = crate::usage_schema::open_usage_database().await?;
    let row = sqlx::query(
        "SELECT
            SUM(CASE WHEN data_source = 'route' THEN 1 ELSE 0 END) AS route_records,
            SUM(CASE WHEN data_source = 'session_log' THEN 1 ELSE 0 END) AS session_fallback_records,
            SUM(CASE WHEN data_source = 'route' AND attribution_status <> 'resolved' THEN 1 ELSE 0 END) AS unattributed_records,
            SUM(CASE WHEN usage_status IN ('missing', 'invalid') THEN 1 ELSE 0 END) AS missing_usage_records
         FROM usage_records
         WHERE started_at_ms BETWEEN ?1 AND ?2
           AND (?3 IS NULL OR source = ?3)",
    )
    .bind(bounds.start_at)
    .bind(bounds.end_at)
    .bind(source_filter)
    .fetch_one(&mut connection)
    .await
    .map_err(|err| format!("usage_quality_query_failed: {err}"))?;
    Ok(HistoryStatsDataQuality {
        route_records: row.try_get::<i64, _>("route_records").unwrap_or(0).max(0) as usize,
        session_fallback_records: row
            .try_get::<i64, _>("session_fallback_records")
            .unwrap_or(0)
            .max(0) as usize,
        unattributed_records: row
            .try_get::<i64, _>("unattributed_records")
            .unwrap_or(0)
            .max(0) as usize,
        missing_usage_records: row
            .try_get::<i64, _>("missing_usage_records")
            .unwrap_or(0)
            .max(0) as usize,
    })
}

// 用匹配路由事实替换本地用量并重建统计，将未匹配路由追加到总量、模型与来源维度。
pub(super) async fn merge_route_usage_into_history_stats(
    response: &mut HistoryStatsResponse,
    days: &mut BTreeMap<i64, Vec<HistoryStatsSessionFact>>,
    bounds: StatsTimeBounds,
    _source_filter: Option<&str>,
    _target_project: Option<&str>,
    target_project_paths: &[String],
    mut routes: StatsRouteScope,
) -> Result<(), String> {
    if routes.records.is_empty() {
        return Ok(());
    }
    // Cover additional sources such as OpenCode that contribute already scoped facts here.
    if !target_project_paths.is_empty() && !routes.project_candidates.is_empty() {
        for fact in days.values().flatten() {
            routes.note_project_session(&fact.summary, target_project_paths);
            if routes.project_candidates.is_empty() {
                break;
            }
        }
    }
    if !target_project_paths.is_empty() && routes.project_members.is_empty() {
        return Ok(());
    }
    let mut matched_route_records = HashSet::new();
    for fact in days.values_mut().flatten() {
        let indices = routes.matching_indices(
            &fact.summary.source,
            &fact.summary.session_id,
            fact.occurred_at,
        );
        // 多个路由的时间、token 都可能相同；保持 SQL 原始行顺序决定优先级。
        if let Some(index) = indices
            .iter()
            .copied()
            .filter(|&index| {
                !matched_route_records.contains(&index)
                    && routes.belongs_to_project(index, target_project_paths)
                    && route_record_matches_fact(&routes.records[index], fact)
            })
            .min()
        {
            let record = &routes.records[index];
            matched_route_records.insert(index);
            fact.usage_measured = true;
            fact.stats = reprice_usage_stats(
                record.model.as_deref(),
                UsageStatsScan {
                    input_tokens: record.usage.input_tokens,
                    output_tokens: record.usage.output_tokens,
                    cache_read_tokens: record.usage.cache_read_tokens,
                    cache_creation_tokens: record.usage.cache_creation_tokens,
                    total_cost_usd: 0.0,
                    unpriced_tokens: 0,
                },
            );
            fact.model = record.model.clone();
        }
    }
    if !matched_route_records.is_empty() {
        *response = build_history_stats_response(days, bounds);
    }
    let mut route_total = UsageStatsScan::default();
    let mut route_models: HashMap<String, UsageStatsScan> = HashMap::new();
    let mut route_sources: HashMap<String, UsageStatsScan> = HashMap::new();
    for (index, record) in routes.records.into_iter().enumerate() {
        if matched_route_records.contains(&index)
            || (!target_project_paths.is_empty()
                && !record
                    .session_id
                    .as_ref()
                    .is_some_and(|id| routes.project_members.contains(id)))
        {
            continue;
        }
        let usage = UsageTokenScan {
            input_tokens: record.usage.input_tokens,
            output_tokens: record.usage.output_tokens,
            cache_read_tokens: record.usage.cache_read_tokens,
            cache_creation_tokens: record.usage.cache_creation_tokens,
            explicit_cost_usd: None,
        };
        let priced = calculate_usage_cost(record.model.as_deref(), usage);
        route_total.input_tokens = route_total.input_tokens.saturating_add(priced.input_tokens);
        route_total.output_tokens = route_total
            .output_tokens
            .saturating_add(priced.output_tokens);
        route_total.cache_read_tokens = route_total
            .cache_read_tokens
            .saturating_add(priced.cache_read_tokens);
        route_total.cache_creation_tokens = route_total
            .cache_creation_tokens
            .saturating_add(priced.cache_creation_tokens);
        route_total.total_cost_usd += priced.total_cost_usd;
        route_total.unpriced_tokens = route_total
            .unpriced_tokens
            .saturating_add(priced.unpriced_tokens);
        if let Some(model) = record.model.clone() {
            let entry = route_models.entry(model).or_default();
            entry.input_tokens = entry.input_tokens.saturating_add(priced.input_tokens);
            entry.output_tokens = entry.output_tokens.saturating_add(priced.output_tokens);
            entry.cache_read_tokens = entry
                .cache_read_tokens
                .saturating_add(priced.cache_read_tokens);
            entry.cache_creation_tokens = entry
                .cache_creation_tokens
                .saturating_add(priced.cache_creation_tokens);
            entry.total_cost_usd += priced.total_cost_usd;
            entry.unpriced_tokens = entry.unpriced_tokens.saturating_add(priced.unpriced_tokens);
        }
        let entry = route_sources.entry(record.source).or_default();
        entry.input_tokens = entry.input_tokens.saturating_add(priced.input_tokens);
        entry.output_tokens = entry.output_tokens.saturating_add(priced.output_tokens);
        entry.cache_read_tokens = entry
            .cache_read_tokens
            .saturating_add(priced.cache_read_tokens);
        entry.cache_creation_tokens = entry
            .cache_creation_tokens
            .saturating_add(priced.cache_creation_tokens);
        entry.total_cost_usd += priced.total_cost_usd;
        entry.unpriced_tokens = entry.unpriced_tokens.saturating_add(priced.unpriced_tokens);
    }
    response.total_input_tokens = response
        .total_input_tokens
        .saturating_add(route_total.input_tokens);
    response.total_output_tokens = response
        .total_output_tokens
        .saturating_add(route_total.output_tokens);
    response.total_cache_read_tokens = response
        .total_cache_read_tokens
        .saturating_add(route_total.cache_read_tokens);
    response.total_cache_creation_tokens = response
        .total_cache_creation_tokens
        .saturating_add(route_total.cache_creation_tokens);
    response.total_cost_usd += route_total.total_cost_usd;
    response.total_unpriced_tokens = response
        .total_unpriced_tokens
        .saturating_add(route_total.unpriced_tokens);
    for (model, usage) in route_models {
        if let Some(item) = response
            .model_distribution
            .iter_mut()
            .find(|item| item.model == model)
        {
            item.input_tokens = item.input_tokens.saturating_add(usage.input_tokens);
            item.output_tokens = item.output_tokens.saturating_add(usage.output_tokens);
            item.cache_read_tokens = item
                .cache_read_tokens
                .saturating_add(usage.cache_read_tokens);
            item.cache_creation_tokens = item
                .cache_creation_tokens
                .saturating_add(usage.cache_creation_tokens);
            item.total_cost_usd += usage.total_cost_usd;
            item.unpriced_tokens = item.unpriced_tokens.saturating_add(usage.unpriced_tokens);
        } else {
            response.model_distribution.push(HistoryStatsModelItem {
                model,
                sessions: 0,
                ratio: 0.0,
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_creation_tokens: usage.cache_creation_tokens,
                total_cost_usd: usage.total_cost_usd,
                unpriced_tokens: usage.unpriced_tokens,
            });
        }
    }
    response.model_distribution.sort_by(|left, right| {
        history_stats_total_tokens(right)
            .cmp(&history_stats_total_tokens(left))
            .then(left.model.cmp(&right.model))
    });
    for (source, usage) in route_sources {
        if let Some(item) = response
            .source_distribution
            .iter_mut()
            .find(|item| item.source == source)
        {
            item.input_tokens = item.input_tokens.saturating_add(usage.input_tokens);
            item.output_tokens = item.output_tokens.saturating_add(usage.output_tokens);
            item.cache_read_tokens = item
                .cache_read_tokens
                .saturating_add(usage.cache_read_tokens);
            item.cache_creation_tokens = item
                .cache_creation_tokens
                .saturating_add(usage.cache_creation_tokens);
            item.total_cost_usd += usage.total_cost_usd;
            item.unpriced_tokens = item.unpriced_tokens.saturating_add(usage.unpriced_tokens);
        } else {
            response.source_distribution.push(HistoryStatsSourceItem {
                source,
                sessions: 0,
                messages: 0,
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_creation_tokens: usage.cache_creation_tokens,
                total_cost_usd: usage.total_cost_usd,
                unpriced_tokens: usage.unpriced_tokens,
            });
        }
    }
    Ok(())
}

// 按来源、会话、两分钟事件窗口及兼容模型和 token 口径判断路由事实是否重复。
pub(super) fn route_record_matches_fact(
    record: &crate::usage::RouteUsageRecord,
    fact: &HistoryStatsSessionFact,
) -> bool {
    let Some(session_id) = record.session_id.as_deref() else {
        return false;
    };
    if session_id.trim().is_empty()
        || record.source != fact.summary.source
        || fact.summary.session_id != session_id
    {
        return false;
    }
    if completion_time(record).abs_diff(fact.occurred_at) > ROUTE_MATCH_TOLERANCE_MS as u64 {
        return false;
    }
    if record
        .model
        .as_deref()
        .zip(fact.model.as_deref())
        .is_some_and(|(route_model, session_model)| {
            !route_model.eq_ignore_ascii_case("unknown")
                && !session_model.eq_ignore_ascii_case("unknown")
                && !route_model.eq_ignore_ascii_case(session_model)
        })
    {
        return false;
    }
    let session_total_input = fact
        .stats
        .input_tokens
        .saturating_add(fact.stats.cache_read_tokens)
        .saturating_add(fact.stats.cache_creation_tokens);
    let route_total_input = record
        .usage
        .input_tokens
        .saturating_add(record.usage.cache_read_tokens)
        .saturating_add(record.usage.cache_creation_tokens);
    record.usage.output_tokens == fact.stats.output_tokens
        && (record.usage.input_tokens == fact.stats.input_tokens
            || record.usage.input_tokens == session_total_input
            || route_total_input == fact.stats.input_tokens)
}
