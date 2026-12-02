use super::{
    hour_of_day_for_stats, stats_day_start_offset, stats_day_start_with_offset,
    HistorySessionSummary, HistoryStatsSessionFact, StatsRouteScope, StatsTimeBounds,
    UsageStatsScan,
};
use std::collections::{BTreeMap, HashMap};

/// A response only distinguishes day/hour/model within one session. Keep exact facts
/// where a route can replace a single event; fold the rest before copying the summary.
pub(super) struct StatsSessionBuckets<'a> {
    summary: &'a HistorySessionSummary,
    bounds: StatsTimeBounds,
    routes: &'a StatsRouteScope,
    positions: HashMap<(i64, usize, Option<String>, bool), usize>,
    facts: Vec<(i64, HistoryStatsSessionFact)>,
}

impl<'a> StatsSessionBuckets<'a> {
    pub(super) fn new(
        summary: &'a HistorySessionSummary,
        bounds: StatsTimeBounds,
        routes: &'a StatsRouteScope,
    ) -> Self {
        Self {
            summary,
            bounds,
            routes,
            positions: HashMap::new(),
            facts: Vec::new(),
        }
    }

    fn exact(&self, at: i64) -> bool {
        self.routes
            .needs_exact(&self.summary.source, &self.summary.session_id, at)
    }

    pub(super) fn accepts(&self, at: i64) -> bool {
        (self.bounds.start_at..=self.bounds.end_at).contains(&at) || self.exact(at)
    }

    pub(super) fn push(
        &mut self,
        at: i64,
        model: Option<&str>,
        stats: UsageStatsScan,
        measured: bool,
    ) {
        let exact = self.exact(at);
        if !exact && !(self.bounds.start_at..=self.bounds.end_at).contains(&at) {
            return;
        }
        let day = stats_day_start_with_offset(at, stats_day_start_offset(self.bounds));
        if !exact {
            let key = (
                day,
                hour_of_day_for_stats(at, self.bounds),
                model.map(str::to_owned),
                measured,
            );
            if let Some(&i) = self.positions.get(&key) {
                let sum = &mut self.facts[i].1.stats;
                sum.input_tokens = sum.input_tokens.saturating_add(stats.input_tokens);
                sum.output_tokens = sum.output_tokens.saturating_add(stats.output_tokens);
                sum.cache_read_tokens = sum
                    .cache_read_tokens
                    .saturating_add(stats.cache_read_tokens);
                sum.cache_creation_tokens = sum
                    .cache_creation_tokens
                    .saturating_add(stats.cache_creation_tokens);
                sum.unpriced_tokens = sum.unpriced_tokens.saturating_add(stats.unpriced_tokens);
                sum.total_cost_usd += stats.total_cost_usd;
                return;
            }
            self.positions.insert(key, self.facts.len());
        }
        self.facts.push((
            day,
            HistoryStatsSessionFact {
                summary: self.summary.clone(),
                occurred_at: at,
                model: model.map(str::to_owned),
                usage_measured: measured,
                stats,
            },
        ));
    }

    pub(super) fn finish_into(self, days: &mut BTreeMap<i64, Vec<HistoryStatsSessionFact>>) {
        for (day, fact) in self.facts {
            days.entry(day).or_default().push(fact);
        }
    }
}
