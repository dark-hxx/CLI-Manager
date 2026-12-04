//! Only history-index snapshots are compacted; detail and materialization parsers still return full stats.
use super::super::scan_state::IndexUsageSummary;
use super::{
    can_reuse_session_scan, scan_session_computation, session_file_fingerprint,
    wsl_session_fingerprint, HistoryIndexEntry, SessionFileFingerprint, SessionStatsScan,
};
use serde::{
    de::{SeqAccess, Visitor},
    Deserializer,
};
use std::{fmt, path::Path, sync::Arc};

pub(crate) fn compact_index_stats(stats: &mut SessionStatsScan) {
    if stats.usage_events.is_empty() && stats.token_trend.is_empty() {
        return;
    }
    let events = std::mem::take(&mut stats.usage_events);
    let trend_points = std::mem::take(&mut stats.token_trend).len();
    let mut summary = IndexUsageSummary {
        events: events.len(),
        trend_points,
        first: None,
        last: None,
        undated: false,
    };
    for event in events {
        if let Some(at) = event.timestamp_ms {
            summary.first = Some(summary.first.map_or(at, |t| t.min(at)));
            summary.last = Some(summary.last.map_or(at, |t| t.max(at)));
        } else {
            summary.undated = true;
        }
    }
    stats.deferred_usage = Some(summary);
}

// Old v18 JSON contains both vectors. Never materialize all entries with them at once,
// even on the very first start after an upgrade.
pub(super) fn read_summary_entries<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<HistoryIndexEntry>, D::Error> {
    struct Summaries;
    impl<'de> Visitor<'de> for Summaries {
        type Value = Vec<HistoryIndexEntry>;
        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("history index entries")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut summaries = Vec::new();
            while let Some(mut entry) = seq.next_element::<HistoryIndexEntry>()? {
                compact_index_stats(Arc::make_mut(&mut entry.computed.stats));
                summaries.push(entry);
            }
            Ok(summaries)
        }
    }
    deserializer.deserialize_seq(Summaries)
}

pub(crate) fn index_usage_may_overlap(entry: &HistoryIndexEntry, start: i64, end: i64) -> bool {
    let stats = &entry.computed.stats;
    let includes_update = (start..=end).contains(&entry.computed.updated_at);
    match &stats.deferred_usage {
        Some(s) => {
            ((s.undated || s.events == 0) && includes_update)
                || matches!((s.first,s.last), (Some(lo),Some(hi)) if lo <= end && hi >= start)
        }
        None => !stats.usage_events.is_empty() || includes_update,
    }
}

fn fresh_fingerprint(path: &Path) -> SessionFileFingerprint {
    if let Some((distro, linux_path)) = crate::wsl::parse_wsl_unc_path(&path.to_string_lossy()) {
        // The discovery cache cannot verify that a WSL file did not change during parsing.
        wsl_session_fingerprint(&linux_path, &distro)
    } else {
        session_file_fingerprint(path)
    }
}

pub(crate) fn hydrate_index_entry_stats(
    entry: &HistoryIndexEntry,
) -> Result<Arc<SessionStatsScan>, String> {
    let resident = &entry.computed.stats;
    let Some(summary) = &resident.deferred_usage else {
        return Ok(Arc::clone(resident));
    };
    let path = &entry.file_ref.path;
    let before = fresh_fingerprint(path);
    if before == SessionFileFingerprint::default() {
        return Err("history_index_source_unavailable".into());
    }
    if !can_reuse_session_scan(entry.fingerprint, before) {
        return Err("history_index_source_changed".into());
    }
    let parsed = scan_session_computation(path, before.created_at, before.updated_at);
    if !can_reuse_session_scan(before, fresh_fingerprint(path)) {
        return Err("history_index_source_changed".into());
    }
    if parsed.session_id != entry.computed.session_id
        || parsed.stats.usage_events.len() != summary.events
        || parsed.stats.token_trend.len() != summary.trend_points
    {
        // Do not turn an unreadable/changed source into a single synthetic lifetime event.
        return Err("history_index_source_unavailable".into());
    }
    Ok(parsed.stats)
}

// Active transcripts may be appended after the summary was published. Refresh
// just that file; do not silently drop unrelated offline sessions by relisting roots.
pub(crate) fn rescan_changed_index_entry(
    entry: &HistoryIndexEntry,
) -> Result<HistoryIndexEntry, String> {
    let path = &entry.file_ref.path;
    let before = fresh_fingerprint(path);
    if before == SessionFileFingerprint::default() {
        return Err("history_index_source_unavailable".into());
    }
    let computed = scan_session_computation(path, before.created_at, before.updated_at);
    if computed.session_id != entry.computed.session_id
        || (computed.message_count == 0
            && computed.stats.usage_events.is_empty()
            && (entry.computed.message_count > 0
                || entry
                    .computed
                    .stats
                    .deferred_usage
                    .as_ref()
                    .is_some_and(|s| s.events > 0)))
        || !can_reuse_session_scan(before, fresh_fingerprint(path))
    {
        return Err("history_index_source_changed".into());
    }
    Ok(HistoryIndexEntry {
        file_ref: entry.file_ref.clone(),
        fingerprint: before,
        computed,
    })
}
