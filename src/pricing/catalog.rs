use super::*;
use crate::model::Tool;

pub(super) struct Model {
    pub id: String,
    pub source: String,
    pub rates: Option<Rates>,
}

pub(super) struct Candidates {
    pub items: Vec<(String, Rates)>,
    pub selected: usize,
    pub fetched: Option<[Option<std::time::Instant>; 2]>,
}

impl Candidates {
    pub fn chosen(&self) -> &(String, Rates) {
        &self.items[self.selected]
    }
    pub fn expired(&self) -> bool {
        let Some(feed) = self.chosen().1.source else {
            return false;
        };
        self.fetched
            .and_then(|times| times[feed as usize])
            .is_none_or(|time| time.elapsed() >= sync::FRESH)
    }
}

// Build a comparison key only for suggestions. Never strip a meaningful tier like -mini or -high.
pub(super) fn comparison_key(id: &str) -> String {
    let mut key = edition_key(id);
    for len in [11, 9] {
        if let Some(last) = key.get(key.len().saturating_sub(len)..)
            && last.len() == len
            && last.bytes().enumerate().all(|(i, b)| {
                if i == 0 || len == 11 && matches!(i, 5 | 8) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            key.truncate(key.len() - len);
            break;
        }
    }
    key
}

// Prefer the requested dated edition when several gateways share the same base ID.
pub(super) fn edition_key(id: &str) -> String {
    let name = id.rsplit('/').next().unwrap_or(id);
    let mut key = name
        .split([':', '['])
        .next()
        .unwrap_or(name)
        .to_lowercase()
        .replace(['.', '@'], "-");
    if let Some(alias) = key
        .strip_prefix("global-anthropic-")
        .or_else(|| key.strip_prefix("anthropic-"))
    {
        key = alias.to_owned();
    }
    if let Some((prefix, suffix)) = key.rsplit_once('-')
        && (suffix == "latest"
            || suffix.strip_prefix('v').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }))
    {
        key.truncate(prefix.len());
    }
    key
}

pub(super) fn tokens(key: &str) -> Vec<&str> {
    key.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Distance for names wrapped by gateways, such as `relay--gemini-4-neon-cc-format`.
/// Only a fallback for suggestions; lower is closer. Sibling models never match, and a
/// shorter version (`opus-4`) is not offered for a longer one (`opus-4-9`).
pub(super) fn wrapped_distance(target: &[&str], remote: &[&str]) -> Option<usize> {
    if target.is_empty() || remote.is_empty() {
        return None;
    }
    let chars = |parts: &[&str]| parts.concat();
    if chars(target) == chars(remote) {
        return Some(0);
    }
    if target.len().min(remote.len()) < 2 {
        return None;
    }
    let number = |part: &str| part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit());
    let same_version = |base: &[&str], next: Option<&&str>| {
        !(base.last().is_some_and(|part| number(part)) && next.is_some_and(|part| number(part)))
    };
    let extra = target.len().abs_diff(remote.len());
    if target
        .windows(remote.len())
        .enumerate()
        .any(|(i, part)| part == remote && same_version(remote, target.get(i + remote.len())))
    {
        return Some(1000 + extra);
    }
    // Reordered names: claude-4-sonnet / claude-sonnet-4.
    if remote.len() <= target.len()
        && remote.iter().all(|part| target.contains(part))
        && target
            .iter()
            .all(|part| !number(part) || remote.contains(part))
    {
        return Some(2000 + extra);
    }
    (remote.starts_with(target) && same_version(target, remote.get(target.len())))
        .then_some(3000 + extra)
}

impl PriceEditor {
    pub(super) fn finish_scan(&mut self, prefs: &Settings, history: Option<History>) {
        self.history = history;
        self.scanning = None;
        self.search = Line::default();
        let (models, _) = self.discover(prefs, Filter::All);
        self.discovery = Some(models.iter().filter(|m| !m.source.is_empty()).count());
        let ids: std::collections::BTreeSet<_> = models.iter().map(|m| &m.id).collect();
        self.candidates.retain(|id, _| ids.contains(id));
        self.filter = Filter::Missing;
        self.top();
    }

    pub(super) fn discover(&self, prefs: &Settings, filter: Filter) -> (Vec<Model>, usize) {
        self.models(prefs, filter, self.search.query.trim())
    }

    pub(super) fn models(
        &self,
        prefs: &Settings,
        filter: Filter,
        search: &str,
    ) -> (Vec<Model>, usize) {
        let mut sources = BTreeMap::<String, Vec<String>>::new();
        for provider in &prefs.providers {
            let Some(cfg) = &provider.managed else {
                continue;
            };
            let mapping =
                serde_json::from_str::<BTreeMap<String, String>>(&cfg.mapping).unwrap_or_default();
            for id in provider.effective_models(prefs) {
                if model_name(&id) && !mapping.values().any(|target| target == &id) {
                    sources.entry(id).or_default().push(provider.name.clone());
                }
            }
            for (alias, id) in mapping {
                if model_name(&id) {
                    sources
                        .entry(id)
                        .or_default()
                        .push(format!("{} · {} →", provider.name, alias));
                }
            }
        }
        if let Some(history) = &self.history {
            for (id, counts) in &history.rows {
                if !model_name(id) {
                    continue;
                }
                let tokens = counts.iter().copied().map(u128::from).sum::<u128>();
                sources.entry(id.clone()).or_default().push(format!(
                    "{} · {tokens} tokens",
                    prefs.lang.t("历史", "History")
                ));
            }
        }
        for id in prefs.pricing.0.keys() {
            sources.entry(id.clone()).or_default();
        }
        let total = sources.len();
        let query = search.to_lowercase();
        let mut rows = Vec::new();
        for (id, names) in sources {
            let rates = prefs.pricing.0.get(&id);
            let candidate = self.candidates.get(&id);
            match filter {
                Filter::Saved if rates.is_none() => continue,
                Filter::Missing if rates.is_some() => continue,
                Filter::Candidates if candidate.is_none() => continue,
                _ => {}
            }
            let source = names.join("  /  ");
            if !query.is_empty()
                && !id.to_lowercase().contains(&query)
                && !source.to_lowercase().contains(&query)
                && !rates.is_some_and(|r| r.source_id.to_lowercase().contains(&query))
                && !rates
                    .and_then(|r| r.source)
                    .is_some_and(|f| f.name().to_lowercase().contains(&query))
                && !candidate.is_some_and(|c| {
                    c.items
                        .iter()
                        .any(|(name, rates)| rates.label(name).to_lowercase().contains(&query))
                })
            {
                continue;
            }
            rows.push(Model {
                id,
                source,
                rates: rates.cloned(),
            });
        }
        rows.sort_by_key(|m| m.rates.is_none());
        (rows, total)
    }

    pub(super) fn match_prices(&mut self, prefs: &Settings) {
        self.close_screen();
        self.online.status = None;
        self.discovery = None;
        self.unmatched.clear();
        let (targets, _) = self.discover(prefs, Filter::Missing);
        let mut index = BTreeMap::<String, Vec<&str>>::new();
        for id in prefs.pricing.model_names() {
            let key = comparison_key(id);
            if !key.is_empty() {
                index.entry(key).or_default().push(id);
            }
        }
        let mut aliases = BTreeMap::<String, Vec<String>>::new();
        for cfg in prefs.providers.iter().filter_map(|p| p.managed.as_ref()) {
            if let Ok(mapping) = serde_json::from_str::<BTreeMap<String, String>>(&cfg.mapping) {
                for (a, b) in mapping {
                    aliases.entry(a.clone()).or_default().push(b.clone());
                    aliases.entry(b).or_default().push(a);
                }
            }
        }
        let mut matched = 0;
        for target in &targets {
            let direct = aliases
                .get(&target.id)
                .into_iter()
                .flatten()
                .map(String::as_str);
            let related = index
                .get(&comparison_key(&target.id))
                .into_iter()
                .flatten()
                .copied();
            let mut items = Vec::new();
            for id in direct.chain(related) {
                if let Some(rates) = prefs.pricing.0.get(id)
                    && !items.iter().any(|(name, _)| name == id)
                {
                    items.push((
                        id.to_owned(),
                        Rates {
                            usd_e8: rates.usd_e8,
                            ..Default::default()
                        },
                    ));
                    if items.len() == 5 {
                        break;
                    }
                }
            }
            if !items.is_empty() {
                matched += 1;
                self.candidates.insert(
                    target.id.clone(),
                    Candidates {
                        items,
                        selected: 0,
                        fetched: None,
                    },
                );
            }
        }
        self.filter = if matched == 0 {
            Filter::Missing
        } else {
            Filter::Candidates
        };
        if matched == 0 {
            self.error = Some(
                prefs
                    .lang
                    .t(
                        "当前范围没有可匹配的本地价格。可手动添加或粘贴价格表。",
                        "No saved prices match this scope. Add a price or paste a table.",
                    )
                    .to_owned(),
            );
        }
        self.top();
    }

    pub(super) fn preview_matches(&mut self, prefs: &Settings) {
        let (targets, _) = self.discover(prefs, self.filter);
        let items: Vec<_> = targets
            .into_iter()
            .filter_map(|target| {
                let (_, rate) = self.candidates.get(&target.id)?.chosen();
                Some((target.id, rate.clone()))
            })
            .collect();
        if !items.is_empty() {
            self.close_screen();
            self.screen = Screen::Review(items);
        }
    }
}

impl Workspace {
    pub(super) fn match_prices(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.prices.match_prices(&self.prefs);
        cx.notify();
    }

    pub(super) fn scan_price_models(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.prices.close_screen();
        self.prices.online.status = None;
        self.prices.unmatched.clear();
        self.prices.discovery = None;
        let sources = self.prefs.session_sources.clone();
        if [Tool::Codex, Tool::Claude]
            .into_iter()
            .all(|t| !sources.has(t))
        {
            self.prices.finish_scan(&self.prefs, None);
            cx.notify();
            return;
        }
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        self.prices.scanning = Some(owner);
        let current = request.clone();
        let writable = self.workspace_writable();
        let task = cx.background_spawn(async move {
            sources.price_history_cached(writable, || current.strong_count() > 0)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if request.strong_count() == 0 || !ui.in_pricing() {
                    return;
                }
                ui.prices.finish_scan(&ui.prefs, Some(result));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
