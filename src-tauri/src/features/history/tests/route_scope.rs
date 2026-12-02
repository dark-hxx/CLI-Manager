use super::*;

const DAY: i64 = 86_400_000;

fn bounds() -> StatsTimeBounds {
    StatsTimeBounds {
        start_at: 0,
        end_at: DAY - 1,
        start_day: 0,
        range_days: 1,
        explicit: true,
    }
}

fn route(source: &str, id: Option<&str>, start: i64, completed: Option<i64>) -> RouteUsageRecord {
    RouteUsageRecord {
        source: source.into(),
        session_id: id.map(str::to_owned),
        project_key: Some("p".into()),
        file_path: None,
        timestamp_ms: start,
        completed_at_ms: completed,
        model: None,
        usage: crate::usage::UsageTokens {
            input_tokens: 100,
            output_tokens: 20,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        },
        usage_status: "complete".into(),
    }
}

fn fact(source: &str, id: &str, at: i64) -> HistoryStatsSessionFact {
    HistoryStatsSessionFact {
        summary: HistorySessionSummary {
            source: source.into(),
            session_id: id.into(),
            project_key: "-scope-p".into(),
            file_size: None,
            parent_session_id: None,
            title: "fixture".into(),
            file_path: "fixture.jsonl".into(),
            cwd: None,
            created_at: 1,
            updated_at: 2,
            message_count: 1,
            branch: None,
        },
        usage_measured: true,
        occurred_at: at,
        model: None,
        stats: UsageStatsScan {
            input_tokens: 100,
            output_tokens: 20,
            ..Default::default()
        },
    }
}

#[test]
fn route_scope_indexes_completion_and_fallback_with_inclusive_disjoint_windows() {
    let mut ignored = route("claude", Some("a"), 1, Some(999_999));
    ignored.usage_status = "missing".into();
    let scope = StatsRouteScope::from_records(
        vec![
            route("claude", Some("a"), 1, Some(DAY)),
            route("claude", Some("a"), 250_000, None),
            route("codex", Some("a"), 2, Some(999_999)),
            ignored,
        ],
        Some("claude"),
        Some("p"),
    );
    assert_eq!(
        scope.read_windows("claude", "a", bounds()),
        vec![(0, DAY + 120_000)]
    );
    assert!(scope.needs_exact("claude", "a", 130_000));
    assert!(scope.needs_exact("claude", "a", DAY + 120_000));
    assert!(!scope.needs_exact("claude", "a", DAY + 120_001));
    assert!(!scope.needs_exact("claude", "a", 999_999));
    assert!(!scope.needs_exact("codex", "a", DAY));
    assert!(!scope.needs_exact("claude", "b", DAY));
    assert!(scope.has_match_candidates("claude", "a"));
    assert!(!scope.has_match_candidates("codex", "a"));
}

#[test]
fn route_scope_extreme_timestamps_clamp_instead_of_overflowing() {
    let scope = StatsRouteScope::from_records(
        vec![
            route("claude", Some("a"), 0, Some(i64::MIN)),
            route("claude", Some("a"), 1, Some(i64::MAX)),
        ],
        None,
        None,
    );
    assert_eq!(
        scope.read_windows("claude", "a", bounds()),
        vec![
            (i64::MIN, i64::MIN + 120_000),
            (0, DAY - 1),
            (i64::MAX - 120_000, i64::MAX),
        ]
    );
    assert!(scope.needs_exact("claude", "a", i64::MIN));
    assert!(scope.needs_exact("claude", "a", i64::MAX));
    assert!(!route_record_matches_fact(
        &scope.records[0],
        &fact("claude", "a", i64::MAX)
    ));
}

#[tokio::test]
async fn route_scope_reordered_completion_retains_first_sql_record_priority() {
    let mut first = route("claude", Some("a"), 1000, Some(20_000));
    let mut second = route("claude", Some("a"), 2000, Some(15_000));
    first.model = Some("first".into());
    second.model = Some("second".into());
    let scope = StatsRouteScope::from_records(vec![first, second], None, None);
    let mut days = BTreeMap::from([(0, vec![fact("claude", "a", 17_000)])]);
    let mut response = build_history_stats_response(&days, bounds());
    merge_route_usage_into_history_stats(
        &mut response,
        &mut days,
        bounds(),
        None,
        None,
        &[],
        scope,
    )
    .await
    .unwrap();
    assert_eq!(days[&0][0].model.as_deref(), Some("first"));
    assert_eq!(response.total_output_tokens, 40);
}

#[test]
fn route_scope_distant_completion_does_not_read_weeks_between_windows() {
    let after = 31 * DAY;
    let scope = StatsRouteScope::from_records(
        vec![
            route("claude", Some("a"), 1, Some(after)),
            route("claude", Some("a"), 2, Some(after + 60_000)),
            route("claude", Some("b"), 2, Some(4 * DAY)),
        ],
        None,
        None,
    );
    assert_eq!(
        scope.read_windows("claude", "a", bounds()),
        vec![(0, DAY - 1), (after - 120_000, after + 180_000)]
    );
    assert_eq!(
        scope.read_windows("other", "a", bounds()),
        vec![(0, DAY - 1)]
    );
    assert!(!scope.needs_exact("claude", "a", DAY * 15));
}

#[tokio::test]
async fn route_scope_preserves_next_day_completion_dedup_when_request_started_today() {
    let scope = StatsRouteScope::from_records(
        vec![route("claude", Some("a"), DAY - 10, Some(DAY + 240_000))],
        None,
        None,
    );
    let mut days = BTreeMap::from([(DAY, vec![fact("claude", "a", DAY + 240_000)])]);
    let mut response = build_history_stats_response(&days, bounds());
    merge_route_usage_into_history_stats(
        &mut response,
        &mut days,
        bounds(),
        None,
        None,
        &[],
        scope,
    )
    .await
    .unwrap();
    assert_eq!(
        response.total_input_tokens, 0,
        "matched outside-date fact must not be billed as unmatched today"
    );
}

#[tokio::test]
async fn route_scope_project_membership_does_not_require_a_fact_in_the_requested_dates() {
    let paths = vec!["/scope/p".to_owned()];
    let mut scope = StatsRouteScope::from_records(
        vec![
            route("claude", Some("owned"), 1, None),
            route("claude", Some("other"), 2, None),
            route("claude", None, 3, None),
        ],
        None,
        None,
    );
    scope.note_project_session(&fact("claude", "owned", -10 * DAY).summary, &paths);
    let mut days = BTreeMap::new();
    let mut response = build_history_stats_response(&days, bounds());
    merge_route_usage_into_history_stats(
        &mut response,
        &mut days,
        bounds(),
        None,
        None,
        &paths,
        scope,
    )
    .await
    .unwrap();
    assert_eq!(response.total_input_tokens, 100);
    assert_eq!(response.total_output_tokens, 20);
}

#[tokio::test]
async fn route_scope_unscoped_request_keeps_unattributed_route_without_session_facts() {
    let scope = StatsRouteScope::from_records(vec![route("codex", None, 11, None)], None, None);
    let mut days = BTreeMap::new();
    let mut response = build_history_stats_response(&days, bounds());
    merge_route_usage_into_history_stats(
        &mut response,
        &mut days,
        bounds(),
        None,
        None,
        &[],
        scope,
    )
    .await
    .unwrap();
    assert_eq!(response.total_input_tokens, 100);
}
