//! The two public price lists are fetched without model IDs or provider information.
//! Matching is local. Cache entries are never consulted by the cost calculator.
use super::*;
use serde_json::Value;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

pub(super) const FRESH: Duration = Duration::from_secs(120);
const MAX_TARGETS: usize = 500;
const MAX_BYTES: usize = 12 * 1024 * 1024;
const MAX_ROWS: usize = 25_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Feed {
    LiteLLM,
    OpenRouter,
}

impl Feed {
    pub fn name(self) -> &'static str {
        match self {
            Self::LiteLLM => "LiteLLM",
            Self::OpenRouter => "OpenRouter",
        }
    }
    fn url(self) -> &'static str {
        match self {
            Self::LiteLLM => {
                "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json"
            }
            Self::OpenRouter => "https://openrouter.ai/api/v1/models",
        }
    }

    fn fields(self) -> [&'static [&'static str]; 4] {
        match self {
            Self::LiteLLM => [
                &["input_cost_per_token", "prompt_cost_per_token"],
                &["output_cost_per_token", "completion_cost_per_token"],
                &[
                    "cache_read_input_token_cost",
                    "input_cost_per_token_cache_read",
                ],
                &[
                    "cache_creation_input_token_cost",
                    "input_cost_per_token_cache_creation",
                ],
            ],
            Self::OpenRouter => [
                &["prompt"],
                &["completion"],
                &["input_cache_read", "cache_read", "cache"],
                &["input_cache_write", "cache_creation", "cache_write"],
            ],
        }
    }

    fn rates(self, row: &Value) -> Option<Rates> {
        let mut usd_e8 = [0; 4];
        let mut omitted = 0;
        let mut primary = false;
        for (i, keys) in self.fields().into_iter().enumerate() {
            if let Some(value) = keys
                .iter()
                .filter_map(|&key| row.get(key))
                .find(|v| !v.is_null())
            {
                usd_e8[i] = match value {
                    Value::Number(n) => token_cost(&n.to_string())?,
                    Value::String(s) => token_cost(s)?,
                    _ => return None,
                };
                primary |= i < 2;
            } else {
                omitted |= 1 << i;
            }
        }
        primary.then_some(Rates {
            usd_e8,
            source: Some(self),
            omitted,
            ..Default::default()
        })
    }
}

// Convert USD/token to integer 10^-8 USD per million (×10^14), including scientific notation.
// Reject invalid/negative rates rather than silently turning an unavailable price into "free".
fn token_cost(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    let (base, exp) = match s.split_once(['e', 'E']) {
        Some((base, exponent)) => (base, exponent.parse::<i16>().ok()? as i32),
        None => (s, 0),
    };
    let (whole, fraction) = base.split_once('.').unwrap_or((base, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(0);
    }
    let width = digits.len() as i32 + 14 + exp - fraction.len() as i32;
    if !(0..=15).contains(&width) {
        return None;
    }
    let width = width as usize;
    let (integer, tail) = digits.split_at(width.min(digits.len()));
    let mut value = if integer.is_empty() {
        0
    } else {
        integer.parse::<u64>().ok()?
    };
    value *= 10u64.pow((width - integer.len()) as u32);
    if tail.as_bytes().first().is_some_and(|b| *b >= b'5') {
        value += 1;
    }
    (1..=MAX_RATE).contains(&value).then_some(value)
}

struct Snapshot {
    fetched: Instant,
    fetched_ms: i64,
    by_key: BTreeMap<String, Vec<(String, Rates)>>,
    count: usize,
}

impl Snapshot {
    fn parse(feed: Feed, bytes: &[u8], current: &dyn Fn() -> bool) -> Option<Self> {
        if bytes.len() > MAX_BYTES || !current() {
            return None;
        }
        let root: Value = serde_json::from_slice(bytes).ok()?;
        let mut by_key = BTreeMap::<String, Vec<(String, Rates)>>::new();
        let mut count = 0;
        let mut add = |id: &str, data: &Value| {
            if !model_name(id) {
                return;
            }
            let Some(rates) = feed.rates(data) else {
                return;
            };
            let key = catalog::comparison_key(id);
            if key.is_empty() {
                return;
            }
            let list = by_key.entry(key).or_default();
            if list.len() < 128 && !list.iter().any(|(name, _)| name == id) {
                list.push((id.to_owned(), rates));
                count += 1;
            }
        };
        match feed {
            Feed::LiteLLM => {
                let rows = root.as_object()?;
                if rows.len() > MAX_ROWS {
                    return None;
                }
                for (id, data) in rows {
                    if !current() {
                        return None;
                    }
                    add(id, data);
                }
            }
            Feed::OpenRouter => {
                let rows = root["data"].as_array()?;
                if rows.len() > MAX_ROWS {
                    return None;
                }
                for row in rows {
                    if !current() {
                        return None;
                    }
                    if let Some(id) = row["id"].as_str() {
                        add(id, &row["pricing"]);
                    }
                }
            }
        }
        (count > 0).then(|| Self {
            fetched: Instant::now(),
            fetched_ms: jiff::Timestamp::now().as_millisecond(),
            by_key,
            count,
        })
    }
}

type Cache = [Option<Arc<Snapshot>>; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Downloaded,
    Cached,
    Failed,
    Invalid,
}

pub(super) struct Status {
    states: [State; 2],
    matched: usize,
    targets: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Missing,
    Visible,
    Row(String),
}

impl Scope {
    fn targets(&self, editor: &PriceEditor, prefs: &Settings) -> Vec<String> {
        let rows = match self {
            Self::Row(id) => return vec![id.clone()],
            Self::Missing => editor.models(prefs, Filter::Missing, "").0,
            Self::Visible => editor.discover(prefs, editor.filter).0,
        };
        rows.into_iter().map(|row| row.id).collect()
    }
}

#[derive(Default)]
pub(super) struct Online {
    pub pending: Option<Arc<Scope>>,
    pub status: Option<Status>,
    cache: Cache,
}

impl Online {
    pub fn summary(&self, lang: Language) -> Option<(String, bool)> {
        if self.pending.is_some() {
            return Some((
                lang.t(
                    "正在获取 LiteLLM 和 OpenRouter 报价…",
                    "Fetching LiteLLM and OpenRouter prices…",
                )
                .into(),
                false,
            ));
        }
        let status = self.status.as_ref()?;
        let mut warning = false;
        let feeds = [Feed::LiteLLM, Feed::OpenRouter]
            .into_iter()
            .enumerate()
            .map(|(i, feed)| {
                let count = self.cache[i].as_ref().map_or(0, |s| s.count);
                let state = match status.states[i] {
                    State::Failed => lang.t("请求失败", "failed").to_owned(),
                    State::Invalid => lang.t("无有效价格", "invalid data").to_owned(),
                    _ if self.cache[i]
                        .as_ref()
                        .is_none_or(|s| s.fetched.elapsed() >= FRESH) =>
                    {
                        lang.t("已过期", "expired").to_owned()
                    }
                    State::Cached => format!("{} {count}", lang.t("缓存", "cached")),
                    State::Downloaded => count.to_string(),
                };
                warning |= count == 0
                    || self.cache[i]
                        .as_ref()
                        .is_some_and(|s| s.fetched.elapsed() >= FRESH);
                format!("{} {state}", feed.name())
            })
            .collect::<Vec<_>>();
        Some((
            format!(
                "{}  ·  {} {}/{}  ·  {}",
                feeds.join("  ·  "),
                lang.t("匹配", "Matched"),
                status.matched,
                status.targets,
                lang.t("缓存 2 分钟", "2 min cache")
            ),
            warning,
        ))
    }
}

fn load(
    feed: Feed,
    cached: Option<Arc<Snapshot>>,
    current: &dyn Fn() -> bool,
    fetch: &impl Fn(&str, usize, &dyn Fn() -> bool) -> Result<Vec<u8>, String>,
) -> (Option<Arc<Snapshot>>, State) {
    if let Some(cache) = cached.filter(|s| s.fetched.elapsed() < FRESH) {
        return (Some(cache), State::Cached);
    }
    if !current() {
        return (None, State::Failed);
    }
    let Ok(bytes) = fetch(feed.url(), MAX_BYTES, current) else {
        return (None, State::Failed);
    };
    match Snapshot::parse(feed, &bytes, current) {
        Some(snapshot) => (Some(Arc::new(snapshot)), State::Downloaded),
        None => (None, State::Invalid),
    }
}

struct Update {
    cache: Cache,
    status: Status,
    results: BTreeMap<String, Option<Candidates>>,
}

fn sync_prices(
    targets: Vec<String>,
    [lite, router]: Cache,
    current: impl Fn() -> bool + Sync,
    fetch: impl Fn(&str, usize, &dyn Fn() -> bool) -> Result<Vec<u8>, String> + Sync,
) -> Option<Update> {
    if targets.is_empty() || targets.len() > MAX_TARGETS || !current() {
        return None;
    }
    let ((lite, a), (router, b)) = std::thread::scope(|scope| {
        let task = scope.spawn(|| load(Feed::LiteLLM, lite, &current, &fetch));
        let router = load(Feed::OpenRouter, router, &current, &fetch);
        (task.join().unwrap_or((None, State::Failed)), router)
    });
    let cache = [lite, router];
    let mut results = BTreeMap::new();
    let mut status = Status {
        states: [a, b],
        matched: 0,
        targets: targets.len(),
    };
    let names: Vec<_> = cache
        .iter()
        .flatten()
        .flat_map(|snap| {
            snap.by_key
                .iter()
                .map(|(key, matches)| (catalog::tokens(key), matches, snap.fetched_ms))
        })
        .collect();
    for target in targets {
        if !current() {
            return None;
        }
        let key = catalog::comparison_key(&target);
        let edition = catalog::edition_key(&target);
        let effort = key
            .rsplit_once('-')
            .filter(|(_, suffix)| {
                matches!(*suffix, "minimal" | "low" | "medium" | "high" | "xhigh")
            })
            .map(|(base, _)| base);
        let mut ranked = Vec::new();
        for snap in cache.iter().flatten() {
            for name in std::iter::once(key.as_str()).chain(effort) {
                if let Some(matches) = snap.by_key.get(name) {
                    for (id, rates) in matches {
                        // OpenRouter's :free and paid endpoints can share the same base key.
                        if id.ends_with(":free") != target.ends_with(":free") {
                            continue;
                        }
                        let rank = if *id == target {
                            0
                        } else if id.eq_ignore_ascii_case(&target) {
                            1
                        } else if catalog::edition_key(id) == edition {
                            2
                        } else if name == key {
                            3
                        } else {
                            4
                        };
                        ranked.push((rank, id, rates, snap.fetched_ms));
                    }
                }
            }
        }
        // Gateways wrap the real model name with their own prefix and suffix.
        if ranked.is_empty() {
            let wanted = catalog::tokens(&key);
            for (parts, matches, fetched_ms) in &names {
                let Some(distance) = catalog::wrapped_distance(&wanted, parts) else {
                    continue;
                };
                ranked.extend(
                    matches
                        .iter()
                        .filter(|(id, _)| id.ends_with(":free") == target.ends_with(":free"))
                        .map(|(id, rates)| (5 + distance, id, rates, *fetched_ms)),
                );
            }
        }
        // Keep a second feed visible even when the first one has many regional aliases.
        ranked.sort_by_key(|(rank, id, rates, _)| (*rank, rates.source.map(|s| s as usize), *id));
        if let Some((_, _, first, _)) = ranked.first()
            && let Some(other) = ranked
                .iter()
                .position(|(_, _, rate, _)| rate.source != first.source)
            && other >= 5
        {
            ranked.swap(4, other);
        }
        ranked.truncate(5);
        let candidates = (!ranked.is_empty()).then(|| {
            status.matched += 1;
            Candidates {
                selected: 0,
                fetched: Some(
                    cache
                        .each_ref()
                        .map(|snap| snap.as_ref().map(|s| s.fetched)),
                ),
                items: ranked
                    .into_iter()
                    .map(|(_, id, rates, fetched_ms)| {
                        let mut offer = rates.clone();
                        offer.source_id = id.clone();
                        offer.synced_at_ms = Some(fetched_ms);
                        (id.clone(), offer)
                    })
                    .collect(),
            }
        });
        results.insert(target, candidates);
    }
    Some(Update {
        cache,
        status,
        results,
    })
}

impl PriceEditor {
    pub(super) fn after_apply(&mut self, prices: &Pricing) {
        let mut touched = std::collections::BTreeSet::new();
        match &self.screen {
            Screen::Edit(d) => {
                touched.insert(d.model.query.trim());
            }
            Screen::Delete(id) => {
                touched.insert(id);
            }
            Screen::Review(items) | Screen::Import(items) => {
                touched.extend(items.iter().map(|(id, _)| id.as_str()))
            }
            Screen::List => {}
        }
        self.candidates.retain(|target, options| {
            !touched.contains(target.as_str())
                && (options.fetched.is_some()
                    || options.items.iter().all(|(id, rates)| {
                        prices.0.get(id).is_some_and(|v| v.usd_e8 == rates.usd_e8)
                    }))
        });
        self.unmatched.retain(|id| !touched.contains(id.as_str()));
        self.close_screen();
    }

    pub(super) fn expired_review(&self) -> bool {
        let expired = |id: &str| self.candidates.get(id).is_some_and(Candidates::expired);
        match &self.screen {
            Screen::Edit(d) if d.suggested.is_some() => expired(&d.model.query),
            Screen::Review(items) => items.iter().any(|(id, _)| expired(id)),
            _ => false,
        }
    }

    fn accept_sync(&mut self, update: Update, lang: Language, saved: &Pricing) {
        let request = self.online.pending.take();
        self.unmatched.clear();
        self.discovery = None;
        let failed = update.cache.iter().all(Option::is_none);
        let matched = update.status.matched;
        self.online.cache = update.cache;
        self.online.status = Some(update.status);
        self.picking = None;
        if failed {
            self.error = Some(
                lang.t(
                    "两个报价源均不可用，请重试。现有单价不变。",
                    "Both feeds failed. Retry later. Saved prices are unchanged.",
                )
                .into(),
            );
            return;
        }
        for (id, offer) in update.results {
            if let Some(mut options) = offer {
                // Merge once per target, not into the shared feed snapshot. All previews
                // and both commit paths must use exactly the same resolved amounts.
                if let Some(before) = saved.0.get(&id) {
                    if let Some(index) = options
                        .items
                        .iter()
                        .position(|(key, r)| *key == before.source_id && r.source == before.source)
                    {
                        options.selected = index;
                    }
                    for (_, rate) in &mut options.items {
                        for (i, value) in rate.usd_e8.iter_mut().enumerate() {
                            if rate.omitted & (1 << i) != 0 {
                                *value = before.usd_e8[i];
                            }
                        }
                    }
                }
                self.candidates.insert(id, options);
            } else {
                if self
                    .candidates
                    .get(&id)
                    .is_some_and(|c| c.fetched.is_some())
                {
                    self.candidates.remove(&id);
                }
                if !saved.0.contains_key(&id) {
                    self.unmatched.push(id);
                }
            }
        }
        if matched > 0 {
            if request.as_deref() == Some(&Scope::Missing) {
                self.search = Line::default();
            }
            self.filter = Filter::Candidates;
            self.top();
        } else {
            self.error = Some(
                lang.t(
                    "未匹配到报价。可调整筛选、尝试本地匹配或手动添加。",
                    "No matches. Change filters, match locally or enter a price.",
                )
                .into(),
            );
        }
    }
}

impl Workspace {
    pub(super) fn sync_prices(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.prices.online.pending.is_some() || self.prices.scanning.is_some() {
            return;
        }
        self.preedit.clear();
        self.prices.close_screen();
        self.prices.online.status = None;
        self.prices.unmatched.clear();
        let targets = scope.targets(&self.prices, &self.prefs);
        if targets.is_empty() || targets.len() > MAX_TARGETS {
            self.prices.error = Some(
                if targets.is_empty() {
                    self.t(
                        "当前范围没有可同步的模型",
                        "No models to sync in this scope",
                    )
                } else {
                    self.t(
                        "请筛选出 1 至 500 个模型再同步。",
                        "Use the visible scope with at most 500 models.",
                    )
                }
                .into(),
            );
            cx.notify();
            return;
        }
        let owner = Arc::new(scope);
        let request = Arc::downgrade(&owner);
        self.prices.online.pending = Some(owner);
        let current = request.clone();
        let cache = self.prices.online.cache.clone();
        let job = cx.background_spawn(async move {
            sync_prices(
                targets,
                cache,
                || current.strong_count() > 0,
                crate::online::get,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |ui, cx| {
                if request.strong_count() == 0 || !ui.in_pricing() {
                    return;
                }
                if let Some(update) = result {
                    ui.prices.accept_sync(update, ui.lang(), &ui.prefs.pricing);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
