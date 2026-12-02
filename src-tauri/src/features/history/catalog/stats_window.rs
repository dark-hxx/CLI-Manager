use super::*;

#[derive(Default)]
pub(in super::super) struct StatsCatalogWindow {
    pub(in super::super) covered: HashSet<String>,
    pub(in super::super) days: BTreeMap<i64, Vec<HistoryStatsSessionFact>>,
}

struct CatalogStatsSession {
    id: i64,
    summary: HistorySessionSummary,
    has_events: bool,
    has_range_events: bool,
    total: UsageStatsScan,
    model: Option<String>,
}

pub(in super::super) async fn stats_session_facts(
    roots: &HistoryRoots,
    source_filter: Option<&str>,
    target_project: Option<&str>,
    target_project_paths: &[String],
    target_source_instance: Option<&str>,
    bounds: StatsTimeBounds,
    routes: &mut StatsRouteScope,
) -> Result<StatsCatalogWindow, String> {
    let mut conn = open_catalog().await?;
    stats_session_facts_from_v2(
        &mut conn,
        roots,
        source_filter,
        target_project,
        target_project_paths,
        target_source_instance,
        bounds,
        routes,
    )
    .await
}

// Session authority is independent of the requested dates: an out-of-range V2 event
// must still suppress stale local facts without contributing the lifetime session total.
async fn scoped_sessions(
    conn: &mut SqliteConnection,
    roots: &HistoryRoots,
    source_filter: Option<&str>,
    target_project: Option<&str>,
    target_project_paths: &[String],
    target_source_instance: Option<&str>,
    bounds: StatsTimeBounds,
) -> Result<Vec<CatalogStatsSession>, String> {
    let source_filter = source_filter
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("all"));
    let target_project = target_project
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let target_source_instance = target_source_instance
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let mut sql = String::from(
        "SELECT hs.id, i.locations_json, i.transport_kind, i.source_id AS source,
                hs.source_session_id AS session_id, hs.project_key, hs.title,
                COALESCE(hs.primary_path, hs.database_path, hs.raw_key, hs.source_session_id) AS file_path,
                hs.cwd, hs.created_at, hs.updated_at, hs.message_count, hs.branch, hs.parent_session_id,
                hs.input_tokens, hs.output_tokens, hs.cache_read_tokens, hs.cache_creation_tokens, hs.dominant_model,
                EXISTS (SELECT 1 FROM history_usage_events e WHERE e.session_id = hs.id) AS has_events,
                (EXISTS (SELECT 1 FROM history_usage_events e
                         WHERE e.session_id = hs.id AND e.timestamp_ms BETWEEN ? AND ?)
                 OR (hs.updated_at BETWEEN ? AND ? AND EXISTS (
                     SELECT 1 FROM history_usage_events e WHERE e.session_id = hs.id AND e.timestamp_ms IS NULL
                 ))) AS has_range_events
         FROM history_sessions hs
         JOIN history_source_instances i ON i.id = hs.source_instance_id
         WHERE i.activation_state = 'active' AND hs.parse_status = 'ok'
           AND (i.transport_kind <> 'ssh' OR hs.storage_kind = 'remote')",
    );
    if target_source_instance.is_some() {
        sql.push_str(" AND hs.source_instance_id = ?");
    }
    if source_filter.is_some() {
        sql.push_str(" AND i.source_id = ?");
    }
    if target_project.is_some() {
        sql.push_str(" AND hs.project_key = ?");
    }
    sql.push_str(" ORDER BY hs.updated_at DESC, hs.id ASC");

    let mut query = sqlx::query(&sql)
        .bind(bounds.start_at)
        .bind(bounds.end_at)
        .bind(bounds.start_at)
        .bind(bounds.end_at);
    if let Some(source_instance_id) = target_source_instance {
        query = query.bind(source_instance_id);
    }
    if let Some(source) = source_filter {
        query = query.bind(source);
    }
    if let Some(project) = target_project {
        query = query.bind(project);
    }
    let mut rows = query.fetch(&mut *conn);
    let mut sessions = Vec::new();
    let mut selected_root = None;
    while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
        let summary = HistorySessionSummary {
            file_size: None,
            session_id: row.try_get("session_id").map_err(|err| err.to_string())?,
            source: row.try_get("source").map_err(|err| err.to_string())?,
            project_key: row.try_get("project_key").map_err(|err| err.to_string())?,
            title: row.try_get("title").map_err(|err| err.to_string())?,
            file_path: row.try_get("file_path").map_err(|err| err.to_string())?,
            cwd: row.try_get("cwd").map_err(|err| err.to_string())?,
            created_at: row.try_get("created_at").map_err(|err| err.to_string())?,
            updated_at: row.try_get("updated_at").map_err(|err| err.to_string())?,
            message_count: row
                .try_get::<i64, _>("message_count")
                .map_err(|err| err.to_string())?
                .max(0) as usize,
            branch: row.try_get("branch").map_err(|err| err.to_string())?,
            parent_session_id: row
                .try_get("parent_session_id")
                .map_err(|err| err.to_string())?,
        };
        if summary.source == "antigravity" {
            let root = selected_root.get_or_insert_with(|| resolve_antigravity_history_root(roots));
            let configured = row
                .try_get::<String, _>("locations_json")
                .map_err(|err| err.to_string())?;
            let local = row
                .try_get::<String, _>("transport_kind")
                .map_err(|err| err.to_string())?
                != "ssh";
            if !local
                || !antigravity::instance_matches(&configured, roots)
                || !antigravity_path_parts(Path::new(&summary.file_path))
                    .is_some_and(|(origin, _)| antigravity::same_root(&origin, root))
            {
                continue;
            }
        }
        if !target_project_paths.is_empty()
            && !target_project_paths
                .iter()
                .any(|project_path| stats_summary_matches_project_path(&summary, project_path))
        {
            continue;
        }
        let total = row_usage(&row)?;
        let has_events: bool = row.try_get("has_events").map_err(|e| e.to_string())?;
        if has_events || usage_stats_total_tokens(total) > 0 || summary.source == "antigravity" {
            sessions.push(CatalogStatsSession {
                id: row.try_get("id").map_err(|e| e.to_string())?,
                summary,
                total,
                has_events,
                has_range_events: row.try_get("has_range_events").map_err(|e| e.to_string())?,
                model: row.try_get("dominant_model").map_err(|e| e.to_string())?,
            });
        }
    }
    Ok(sessions)
}

fn row_usage(row: &sqlx::sqlite::SqliteRow) -> Result<UsageStatsScan, String> {
    let nonnegative = |key: &str| {
        row.try_get::<i64, _>(key)
            .map(|v| v.max(0) as u64)
            .map_err(|e| e.to_string())
    };
    Ok(UsageStatsScan {
        input_tokens: nonnegative("input_tokens")?,
        output_tokens: nonnegative("output_tokens")?,
        cache_read_tokens: nonnegative("cache_read_tokens")?,
        cache_creation_tokens: nonnegative("cache_creation_tokens")?,
        ..Default::default()
    })
}

// Separate NULLs so both branches can seek by (session_id,timestamp_ms), including
// transcripts whose timestamp is missing and falls back to the session update time.
pub(super) const RANGE_EVENTS: &str = "
    SELECT event_index, timestamp_ms, model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens
      FROM history_usage_events INDEXED BY idx_history_usage_events_session_time
     WHERE session_id = ?1 AND timestamp_ms BETWEEN ?2 AND ?3
    UNION ALL
    SELECT event_index, timestamp_ms, model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens
      FROM history_usage_events INDEXED BY idx_history_usage_events_session_time
     WHERE session_id = ?1 AND timestamp_ms IS NULL AND ?4 BETWEEN ?2 AND ?3";

pub(super) async fn stats_session_facts_from_v2(
    conn: &mut SqliteConnection,
    roots: &HistoryRoots,
    source_filter: Option<&str>,
    target_project: Option<&str>,
    target_project_paths: &[String],
    target_source_instance: Option<&str>,
    bounds: StatsTimeBounds,
    routes: &mut StatsRouteScope,
) -> Result<StatsCatalogWindow, String> {
    let mut tx = conn.begin().await.map_err(|e| e.to_string())?;
    let sessions = scoped_sessions(
        &mut tx,
        roots,
        source_filter,
        target_project,
        target_project_paths,
        target_source_instance,
        bounds,
    )
    .await?;
    let mut result = StatsCatalogWindow::default();
    let ordered_events = format!("{RANGE_EVENTS} ORDER BY event_index");
    for session in &sessions {
        let s = &session.summary;
        result.covered.insert(history_stats_session_key(s));
        let mut buckets = StatsSessionBuckets::new(s, bounds, routes);
        if session.has_events {
            // Most sessions are inactive on a given day. Keep their coverage keys, but
            // don't issue one empty event query per historical session.
            let has_routes = routes.has_match_candidates(&s.source, &s.session_id);
            if !session.has_range_events && !has_routes {
                continue;
            }
            // Exact route matches consume events in their original per-session order.
            let query = if has_routes {
                ordered_events.as_str()
            } else {
                RANGE_EVENTS
            };
            for (start, end) in routes.read_windows(&s.source, &s.session_id, bounds) {
                let mut rows = sqlx::query(query)
                    .bind(session.id)
                    .bind(start)
                    .bind(end)
                    .bind(s.updated_at)
                    .fetch(&mut *tx);
                while let Some(row) = rows.try_next().await.map_err(|e| e.to_string())? {
                    let at = row
                        .try_get::<Option<i64>, _>("timestamp_ms")
                        .map_err(|e| e.to_string())?
                        .unwrap_or(s.updated_at);
                    let model: Option<&str> = row.try_get("model").map_err(|e| e.to_string())?;
                    buckets.push(
                        at,
                        model,
                        reprice_usage_stats(model, row_usage(&row)?),
                        true,
                    );
                }
            }
        } else if buckets.accepts(s.updated_at) {
            let measured = usage_stats_total_tokens(session.total) > 0;
            let model = if measured {
                session.model.as_deref()
            } else {
                None
            };
            buckets.push(
                s.updated_at,
                model,
                reprice_usage_stats(model, session.total),
                measured,
            );
        }
        buckets.finish_into(&mut result.days);
    }
    tx.rollback().await.map_err(|e| e.to_string())?;
    for session in &sessions {
        routes.note_project_session(&session.summary, target_project_paths);
    }
    Ok(result)
}
