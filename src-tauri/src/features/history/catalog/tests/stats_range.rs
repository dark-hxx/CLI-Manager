use super::*;

// Deliberately make session totals differ from event sums so accidental fallbacks are visible.
async fn session(
    conn: &mut SqliteConnection,
    instance: &str,
    id: &str,
    updated_at: i64,
    total: i64,
    events: &[(Option<i64>, i64)],
) {
    let row = sqlx::query(
        "INSERT INTO history_sessions(
            source_instance_id, source_session_id, storage_kind, primary_path, project_key, cwd,
            title, created_at, updated_at, message_count, input_tokens, fingerprint_kind,
            fingerprint_value, parser_version, model_version, parse_status, last_seen_generation,
            indexed_at
         ) VALUES (?1, ?2, 'file', ?3, 'proj', '/fixture', ?2, 1, ?4, 1, ?5, 'file-stat',
                   'fixture', 1, 1, 'ok', 1, 1)",
    )
    .bind(instance)
    .bind(id)
    .bind(format!("/fixture/{id}.jsonl"))
    .bind(updated_at)
    .bind(total)
    .execute(&mut *conn)
    .await
    .unwrap();
    for (index, &(timestamp, input)) in events.iter().enumerate() {
        sqlx::query(
            "INSERT INTO history_usage_events(session_id, event_index, timestamp_ms, input_tokens)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(row.last_insert_rowid())
        .bind(index as i64)
        .bind(timestamp)
        .bind(input)
        .execute(&mut *conn)
        .await
        .unwrap();
    }
}

async fn database() -> SqliteConnection {
    let mut conn = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    ensure_schema(&mut conn).await.unwrap();
    for (instance, source, state) in [
        ("c", "codex", "active"),
        ("g", "gemini", "active"),
        ("old", "codex", "inactive"),
    ] {
        sqlx::query(
            "INSERT INTO history_source_instances(
                id, source_id, environment_kind, environment_key, storage_kind, locations_json,
                settings_hash, activation_state, created_at, updated_at
             ) VALUES (?1, ?2, 'windows', 'windows', 'file', '{}', 'fixture', ?3, 1, 1)",
        )
        .bind(instance)
        .bind(source)
        .bind(state)
        .execute(&mut conn)
        .await
        .unwrap();
    }
    conn
}

fn window() -> StatsTimeBounds {
    StatsTimeBounds {
        start_at: 100,
        end_at: 200,
        start_day: 0,
        range_days: 1,
        explicit: true,
    }
}

// Existing catalog fixtures use timestamps between 0 and 2000 ms, not real user data.
pub(super) async fn fixture_facts(
    conn: &mut SqliteConnection,
    roots: &HistoryRoots,
    source: Option<&str>,
    project: Option<&str>,
    paths: &[String],
    instance: Option<&str>,
) -> Result<Vec<HistoryStatsSessionFact>, String> {
    let bounds = StatsTimeBounds {
        start_at: 0,
        end_at: 2000,
        ..window()
    };
    let catalog = stats_session_facts_from_v2(
        conn,
        roots,
        source,
        project,
        paths,
        instance,
        bounds,
        &mut StatsRouteScope::default(),
    )
    .await?;
    Ok(catalog.days.into_values().flatten().collect())
}

async fn ranged_query(
    conn: &mut SqliteConnection,
    source: Option<&str>,
    project: Option<&str>,
    instance: Option<&str>,
) -> StatsCatalogWindow {
    stats_session_facts_from_v2(
        conn,
        &HistoryRoots::default(),
        source,
        project,
        &[],
        instance,
        window(),
        &mut StatsRouteScope::default(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn ranged_v2_yields_only_inclusive_events_and_real_session_fallbacks() {
    let mut conn = database().await;
    // The session was updated outside the range. Both boundary events must still appear.
    session(
        &mut conn,
        "c",
        "edges",
        500,
        999,
        &[
            (Some(99), 7),
            (Some(100), 11),
            (Some(200), 13),
            (Some(201), 17),
            (None, 82),
        ],
    )
    .await;
    session(&mut conn, "c", "null-time", 150, 999, &[(None, 19)]).await;
    session(&mut conn, "c", "eventless", 200, 23, &[]).await;
    session(&mut conn, "c", "eventless-old", 99, 29, &[]).await;
    // Has an event outside the window: the 999-token session total must NOT be substituted.
    session(&mut conn, "c", "other-day", 150, 999, &[(Some(99), 31)]).await;
    // Known zero usage is a measured fact; absent usage in a Codex session is not.
    session(&mut conn, "c", "zero-event", 150, 999, &[(Some(127), 0)]).await;
    session(&mut conn, "c", "no-usage", 150, 0, &[]).await;
    let result = ranged_query(&mut conn, None, None, None).await;
    let mut sums = std::collections::BTreeMap::new();
    for fact in result.days.values().flatten() {
        assert!(fact.usage_measured);
        assert!((100..=200).contains(&fact.occurred_at));
        *sums.entry(fact.summary.session_id.as_str()).or_insert(0) += fact.stats.input_tokens;
    }
    assert_eq!(
        sums,
        std::collections::BTreeMap::from([
            ("edges", 24),
            ("eventless", 23),
            ("null-time", 19),
            ("zero-event", 0),
        ])
    );
    let response = build_history_stats_response(&result.days, window());
    assert_eq!(response.total_sessions, 4);
    assert_eq!(response.total_input_tokens, 66);
}

#[tokio::test]
async fn ranged_v2_keeps_active_source_project_and_instance_scope() {
    let mut conn = database().await;
    session(
        &mut conn,
        "c",
        "codex-session",
        500,
        999,
        &[(Some(149), 31)],
    )
    .await;
    session(
        &mut conn,
        "old",
        "inactive-session",
        500,
        999,
        &[(Some(150), 53)],
    )
    .await;
    session(
        &mut conn,
        "g",
        "gemini-session",
        500,
        999,
        &[(Some(151), 79)],
    )
    .await;
    for (source, instance, project, expected) in [
        (Some("all"), None, Some("proj"), vec![31, 79]),
        (Some("codex"), None, None, vec![31]),
        (None, Some("g"), None, vec![79]),
        (Some("codex"), Some("g"), None, vec![]),
        (None, None, Some("other"), vec![]),
    ] {
        let result = ranged_query(&mut conn, source, project, instance).await;
        let mut tokens = result
            .days
            .values()
            .flatten()
            .map(|f| f.stats.input_tokens)
            .collect::<Vec<_>>();
        tokens.sort_unstable();
        assert_eq!(
            tokens, expected,
            "source={source:?}, project={project:?}, instance={instance:?}"
        );
    }
}

#[tokio::test]
async fn ranged_v2_keeps_distant_route_match_without_a_session_event_in_the_report_window() {
    let mut conn = database().await;
    let completion = 3 * DAY_MS;
    session(
        &mut conn,
        "c",
        "routed",
        completion,
        999,
        &[(Some(DAY_MS), 17), (None, 29)],
    )
    .await;
    session(&mut conn, "c", "idle", completion, 999, &[(None, 29)]).await;
    let mut routes = StatsRouteScope::from_records(
        vec![crate::usage::RouteUsageRecord {
            source: "codex".into(),
            session_id: Some("routed".into()),
            project_key: None,
            file_path: None,
            timestamp_ms: 150,
            completed_at_ms: Some(completion),
            model: None,
            usage: crate::usage::UsageTokens {
                input_tokens: 29,
                ..Default::default()
            },
            usage_status: "complete".into(),
        }],
        None,
        None,
    );
    let result = stats_session_facts_from_v2(
        &mut conn,
        &HistoryRoots::default(),
        None,
        None,
        &[],
        None,
        window(),
        &mut routes,
    )
    .await
    .unwrap();
    assert_eq!(result.covered.len(), 2);
    let facts: Vec<_> = result.days.values().flatten().collect();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].summary.session_id, "routed");
    assert_eq!(
        (facts[0].occurred_at, facts[0].stats.input_tokens),
        (completion, 29)
    );
}

fn legacy_entry(id: &str, input_tokens: u64) -> HistoryIndexEntry {
    HistoryIndexEntry {
        file_ref: SessionFileRef {
            source: "codex".into(),
            project_key: "proj".into(),
            path: format!("/fixture/{id}.jsonl").into(),
        },
        fingerprint: Default::default(),
        computed: CachedSessionComputation {
            created_at: 1,
            updated_at: 150,
            session_id: id.into(),
            parent_session_id: None,
            title: id.into(),
            message_count: 1,
            branch: None,
            stats: SessionStatsScan {
                input_tokens,
                ..Default::default()
            }
            .into(),
        },
    }
}

#[tokio::test]
async fn ranged_v2_covers_legacy_even_when_all_its_valid_facts_are_outside_range() {
    let mut conn = database().await;
    session(&mut conn, "c", "event-out", 150, 0, &[(Some(201), 0)]).await;
    session(&mut conn, "c", "total-out", 90, 70, &[]).await;
    session(&mut conn, "c", "no-usage", 150, 0, &[]).await;
    session(&mut conn, "c", "overlap", 150, 17, &[]).await;
    let result = ranged_query(&mut conn, None, None, None).await;
    let entries = [
        ("event-out", 1000),
        ("total-out", 2000),
        ("no-usage", 7),
        ("overlap", 3000),
        ("legacy-only", 13),
    ]
    .map(|(id, input)| legacy_entry(id, input))
    .into();
    let mut days = build_legacy_stats_days(
        entries,
        None,
        None,
        &[],
        window(),
        &result.covered,
        &mut StatsRouteScope::default(),
    ).unwrap();
    for (day, facts) in result.days {
        days.entry(day).or_default().extend(facts);
    }
    let response = build_history_stats_response(&days, window());
    assert_eq!(response.total_sessions, 3);
    assert_eq!(response.total_messages, 3);
    assert_eq!(response.total_input_tokens, 7 + 13 + 17);
}

// Two events in the same UTC hour sit on opposite sides of the requested local-hour boundary.
#[tokio::test]
async fn ranged_v2_compaction_preserves_hourly_totals_with_fractional_day_offset() {
    let mut conn = database().await;
    let bounds = StatsTimeBounds {
        start_day: 1_800_000,
        start_at: 1_800_000,
        end_at: 6_000_000,
        ..window()
    };
    session(
        &mut conn,
        "c",
        "hour-split",
        9_000_000,
        0,
        &[
            (Some(5_399_999), 7),
            (Some(5_400_000), 11),
            (Some(5_400_001), 13),
        ],
    )
    .await;
    let result = stats_session_facts_from_v2(
        &mut conn,
        &HistoryRoots::default(),
        None,
        None,
        &[],
        None,
        bounds,
        &mut StatsRouteScope::default(),
    )
    .await
    .unwrap();
    let response = build_history_stats_response(&result.days, bounds);
    let nonempty: Vec<_> = response
        .hourly_activity
        .iter()
        .filter(|h| h.sessions > 0)
        .map(|h| (h.hour, h.sessions, h.messages, h.input_tokens))
        .collect();
    assert_eq!(response.total_sessions, 1);
    assert_eq!(response.total_input_tokens, 31);
    assert_eq!(nonempty, [(0, 1, 1, 7), (1, 1, 1, 24)]);
}

#[tokio::test]
async fn ranged_v2_v6_upgrade_keeps_healthy_fts_and_persisted_usage() {
    let mut conn = database().await;
    session(&mut conn, "c", "kept", 150, 999, &[(Some(150), 37)]).await;
    let message_id = sqlx::query(
        "INSERT INTO history_catalog_messages(roots_key, file_path, message_index, role, content)
         VALUES ('scope', 'fixture.jsonl', 0, 'user', 'history search marker')",
    )
    .execute(&mut conn)
    .await
    .unwrap()
    .last_insert_rowid();
    // A DROP/recreate/rebuild of these FTS tables would lose their configured usermerge.
    let tables = ["history_catalog_messages_fts", "history_messages_fts"];
    for table in tables {
        let set_marker = format!("INSERT INTO {table}({table}, rank) VALUES('usermerge', 7)");
        sqlx::query(&set_marker).execute(&mut conn).await.unwrap();
    }
    sqlx::query("DROP INDEX idx_history_usage_events_session_time")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("PRAGMA user_version = 6")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("UPDATE history_meta SET value = '6' WHERE key = 'schema_version'")
        .execute(&mut conn)
        .await
        .unwrap();
    for _ in 0..2 {
        ensure_schema(&mut conn).await.unwrap();
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(version, HISTORY_INDEX_SCHEMA_VERSION);
        let cols: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM pragma_index_info('idx_history_usage_events_session_time') ORDER BY seqno",
        ).fetch_all(&mut conn).await.unwrap();
        assert_eq!(cols, ["session_id", "timestamp_ms"]);
        for table in tables {
            let marker = format!("SELECT v FROM {table}_config WHERE k = 'usermerge'");
            let setting: i64 = sqlx::query_scalar(&marker)
                .fetch_one(&mut conn)
                .await
                .unwrap();
            assert_eq!(setting, 7);
        }
        let hit: i64 = sqlx::query_scalar(
            "SELECT rowid FROM history_catalog_messages_fts WHERE history_catalog_messages_fts MATCH ?",
        ).bind(fts_trigram_query("marker")).fetch_one(&mut conn).await.unwrap();
        assert_eq!(hit, message_id);
        let result = ranged_query(&mut conn, None, None, None).await;
        assert_eq!(
            build_history_stats_response(&result.days, window()).total_input_tokens,
            37
        );
    }
}

#[tokio::test]
async fn ranged_v2_large_history_uses_time_seek_and_retains_one_bucket() {
    let large = std::env::var("CLIM_STATS_FIXTURE_SCALE").as_deref() == Ok("large");
    let old: i64 = if large { 1_430_688 } else { 12_000 };
    let in_range = 4096_i64;
    let mut conn = database().await;
    session(&mut conn, "c", "many", 500, 999, &[]).await;
    let id: i64 =
        sqlx::query_scalar("SELECT id FROM history_sessions WHERE source_session_id = 'many'")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    // The opt-in large case still runs only against this generated in-memory database.
    let inserted = sqlx::query(
        "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n + 1 FROM seq WHERE n < ?2)
         INSERT INTO history_usage_events(session_id, event_index, timestamp_ms, model, input_tokens)
         SELECT ?1, n, CASE WHEN n < ?3 THEN 90 ELSE 100 + n % 101 END, 'fixture', 2 FROM seq",
    ).bind(id).bind(old + in_range - 1).bind(old).execute(&mut conn).await.unwrap().rows_affected();
    assert_eq!(inserted, (old + in_range) as u64);
    let explain = format!(
        "EXPLAIN QUERY PLAN {}",
        super::super::stats_window::RANGE_EVENTS
    );
    let plan: Vec<String> = sqlx::query(&explain)
        .bind(id)
        .bind(100i64)
        .bind(200i64)
        .bind(500i64)
        .fetch_all(&mut conn)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.get("detail"))
        .collect();
    let seeks: Vec<_> = plan
        .iter()
        .filter(|s| s.contains("SEARCH") && s.contains("idx_history_usage_events_session_time"))
        .collect();
    assert!(
        seeks
            .iter()
            .any(|s| s.contains("timestamp_ms>?") && s.contains("timestamp_ms<?")),
        "{plan:?}"
    );
    assert!(
        seeks.iter().any(|s| s.contains("timestamp_ms=?")),
        "{plan:?}"
    );
    assert!(
        !plan.iter().any(|s| s.contains("SCAN history_usage_events")),
        "{plan:?}"
    );
    let count = format!(
        "SELECT COUNT(*) FROM ({})",
        super::super::stats_window::RANGE_EVENTS
    );
    let returned: i64 = sqlx::query_scalar(&count)
        .bind(id)
        .bind(100_i64)
        .bind(200_i64)
        .bind(500_i64)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(returned, in_range);
    let started = std::time::Instant::now();
    let result = ranged_query(&mut conn, None, None, None).await;
    let query_ms = started.elapsed().as_millis();
    let buckets = result.days.values().map(Vec::len).sum::<usize>();
    if large {
        println!("stats_range_fixture: source_rows={inserted} outside_rows={old} returned_rows={returned} buckets={buckets} query_ms={query_ms}");
    }
    assert_eq!(buckets, 1);
    let response = build_history_stats_response(&result.days, window());
    assert_eq!(response.total_sessions, 1);
    assert_eq!(response.total_messages, 1);
    assert_eq!(response.total_input_tokens, in_range as u64 * 2);
}
