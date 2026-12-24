//! Only exact, approved local IDs are billable. Suggestions are never used for estimates.
mod catalog;
pub(crate) mod icons;
mod list;
mod reference;
mod sync;
mod toolbar;
mod view;

use crate::{
    find::Line,
    model::{Language, Settings},
    provider::model_name,
    settings::Section,
    workspace::{Page, Workspace},
};
use catalog::{Candidates, Model};
use gpui::{
    AppContext, ClipboardItem, Context, Keystroke, ScrollStrategy, UniformListScrollHandle,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

const MAX_MODELS: usize = 4096;
const SCALE: u64 = 100_000_000;
const MAX_RATE: u64 = 1_000_000 * SCALE;

pub(crate) struct History {
    pub(crate) rows: BTreeMap<String, [u64; 4]>,
    pub(crate) partial: bool,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Pricing(BTreeMap<String, Rates>);

// Integer USD × 10^8 per million tokens; buckets are disjoint and ordered:
// uncached input, output, cache read, cache write.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Rates {
    usd_e8: [u64; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<sync::Feed>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    source_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    synced_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    builtin: bool,
    // Bit i: quote did not supply this bucket. An explicit zero never sets the bit.
    #[serde(default, skip_serializing_if = "is_complete")]
    omitted: u8,
}

fn is_complete(mask: &u8) -> bool {
    *mask == 0
}

fn decimal(value: u128, precision: usize) -> String {
    let unit = 10_u128.pow(precision as u32);
    let whole = value / unit;
    let fraction = value % unit;
    if fraction == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{fraction:0precision$}")
            .trim_end_matches('0')
            .to_string()
    }
}

fn parse_rate(value: &str) -> Option<u64> {
    let raw = value.trim();
    let (major, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if !raw.bytes().any(|b| b.is_ascii_digit())
        || fraction.len() > 8
        || !major
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let major = if major.is_empty() {
        0
    } else {
        major.parse::<u64>().ok()?
    };
    let minor = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().ok()? * 10_u64.pow(8 - fraction.len() as u32)
    };
    major
        .checked_mul(SCALE)?
        .checked_add(minor)
        .filter(|&n| n <= MAX_RATE)
}

impl Rates {
    fn parse(cells: [&str; 4]) -> Option<Self> {
        let [a, b, c, d] = cells.map(parse_rate);
        Some(Self {
            usd_e8: [a?, b?, c?, d?],
            ..Default::default()
        })
    }

    fn label(&self, id: &str) -> String {
        match self.source {
            Some(feed) => format!("{} · {id}", feed.name()),
            None => id.to_owned(),
        }
    }

    fn labels(&self) -> [String; 4] {
        self.usd_e8.map(|n| decimal(u128::from(n), 8))
    }

    fn cost(&self, tokens: [u64; 4]) -> u128 {
        self.usd_e8
            .into_iter()
            .zip(tokens)
            .map(|(rate, count)| u128::from(rate) * u128::from(count))
            .sum()
    }
    fn estimate(&self, tokens: [u64; 4]) -> String {
        decimal(self.cost(tokens), 14)
    }

    fn valid(&self) -> bool {
        self.usd_e8.iter().all(|&v| v <= MAX_RATE)
            && self.omitted < 16
            && (self.source_id.is_empty() || model_name(&self.source_id))
            && self
                .synced_at_ms
                .is_none_or(|ts| ts >= 0 && jiff::Timestamp::from_millisecond(ts).is_ok())
            && if self.source.is_some() {
                !self.builtin
            } else {
                self.omitted == 0 && self.source_id.is_empty() && self.synced_at_ms.is_none()
            }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Saved,
    Missing,
    Candidates,
}

impl Pricing {
    pub(crate) fn merge_legacy_price(&mut self, model: &str, prices: &[String]) -> Option<bool> {
        if !model_name(model) {
            return None;
        }
        if let Some(existing) = self.0.get(model) {
            if !existing.builtin {
                return Some(false);
            }
        } else if self.0.len() >= MAX_MODELS {
            return None;
        }
        let mut rates = Rates::default();
        for (value, target) in prices.iter().zip(&mut rates.usd_e8) {
            // SQLite REAL 可能返回科学计数法，按每百万 token 的 8 位小数保存。
            let number = value.parse::<f64>().ok()?;
            if !number.is_finite() || number < 0.0 {
                return None;
            }
            *target = parse_rate(&format!("{number:.8}"))?;
            if number > 0.0 && *target == 0 {
                return None;
            }
        }
        self.0.insert(model.to_owned(), rates);
        Some(true)
    }

    pub(crate) fn model_names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub(crate) fn usage_cost(&self, rows: &BTreeMap<String, [u64; 4]>) -> (Option<String>, usize) {
        let mut cost = 0u128;
        let mut priced = 0;
        for (model, &tokens) in rows {
            if let Some(rates) = self.0.get(model) {
                cost += rates.cost(tokens);
                priced += 1;
            }
        }
        ((priced > 0).then(|| decimal(cost, 14)), rows.len() - priced)
    }
    #[allow(dead_code)]
    pub(crate) fn model_cost(&self, model: &str, tokens: [u64; 4]) -> Option<String> {
        self.0.get(model).map(|rates| rates.estimate(tokens))
    }

    pub(crate) fn model_cost_e14(&self, model: &str, tokens: [u64; 4]) -> Option<u128> {
        self.0.get(model).map(|rates| rates.cost(tokens))
    }

    pub(crate) fn format_usd_e14(value: u128) -> String {
        const E14: u128 = 100_000_000_000_000;
        const E12: u128 = 1_000_000_000_000;
        const E10: u128 = 10_000_000_000;
        if value == 0 {
            return "$0.00".into();
        }
        if value < E14 {
            let scaled = (value + E10 / 2) / E10;
            format!("${}.{:04}", scaled / 10_000, scaled % 10_000)
        } else {
            let scaled = (value + E12 / 2) / E12;
            format!("${}.{:02}", scaled / 100, scaled % 100)
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.0.len() <= MAX_MODELS
            && self
                .0
                .iter()
                .all(|(id, rates)| model_name(id) && rates.valid())
    }

    fn preview(&self, raw: &str, lang: Language) -> Result<Vec<(String, Rates)>, String> {
        if raw.len() > 1024 * 1024 {
            return Err(lang
                .t("文本不能超过 1 MiB", "Text must not exceed 1 MiB")
                .into());
        }
        let mut items = BTreeMap::new();
        let mut additions = 0;
        let mut first = true;
        for (index, line) in raw.trim_start_matches('\u{feff}').lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let invalid = || {
                format!(
                    "{} {} · {}",
                    lang.t("出错行", "Line"),
                    index + 1,
                    lang.t(
                        "需 5 列，检查 ID、重复项和单价",
                        "Expected 5 columns. Check ID, duplicates and rates."
                    )
                )
            };
            let sep = if line.contains('\t') { '\t' } else { ',' };
            let mut parts = line.split(sep).map(str::trim);
            let cells: [&str; 5] = std::array::from_fn(|_| parts.next().unwrap_or(""));
            if parts.next().is_some() {
                return Err(invalid());
            }
            if first
                && (cells == ["model", "input", "output", "cache_read", "cache_write"]
                    || cells == ["模型ID", "输入", "输出", "缓存读", "缓存写"])
            {
                first = false;
                continue;
            }
            first = false;
            let [id, input, output, read, write] = cells;
            let rates = Rates::parse([input, output, read, write]).ok_or_else(invalid)?;
            if !model_name(id) || items.insert(id.to_owned(), rates).is_some() {
                return Err(invalid());
            }
            additions += usize::from(!self.0.contains_key(id));
            if self.0.len() + additions > MAX_MODELS {
                return Err(limit_error(lang).into());
            }
        }
        if items.is_empty() {
            return Err(lang
                .t("请先复制 CSV 或 TSV 价格表", "Copy CSV or TSV prices first")
                .into());
        }
        Ok(items.into_iter().collect())
    }

    fn apply(&mut self, screen: &Screen, lang: Language) -> Result<&'static str, &'static str> {
        match screen {
            Screen::List => Err(lang.t("请选择一项操作", "Choose an action")),
            Screen::Edit(d) => {
                let (id, rates) = d.validate(self, lang)?;
                if let Some(old) = &d.original {
                    self.0.remove(old);
                }
                self.0.insert(id, rates);
                Ok(lang.t("模型价格已保存", "Model price saved"))
            }
            Screen::Delete(id) => {
                self.0.remove(id);
                Ok(lang.t("已删除模型价格", "Model price removed"))
            }
            Screen::Import(items) | Screen::Review(items) => {
                let new = items
                    .iter()
                    .filter(|(id, _)| !self.0.contains_key(id))
                    .count();
                if new + self.0.len() > MAX_MODELS {
                    return Err(limit_error(lang));
                }
                self.0.extend(items.iter().cloned());
                Ok(lang.t("模型价格已导入", "Model prices imported"))
            }
        }
    }
}

fn limit_error(lang: Language) -> &'static str {
    lang.t("最多保存 4096 个模型", "Up to 4096 models can be saved")
}

#[derive(Default)]
struct Draft {
    original: Option<String>,
    suggested: Option<String>,
    baseline: Option<Rates>,
    model: Line,
    rates: [Line; 4],
    tokens: [Line; 4],
}

impl Draft {
    fn rates(&self) -> Option<Rates> {
        let entered = Rates::parse(self.rates.each_ref().map(|l| l.query.as_str()))?;
        Some(
            self.baseline
                .as_ref()
                .filter(|v| v.usd_e8 == entered.usd_e8)
                .cloned()
                .unwrap_or(entered),
        )
    }

    fn estimate(&self) -> Option<String> {
        let mut counts = [0; 4];
        for (value, field) in counts.iter_mut().zip(&self.tokens) {
            let s = field.query.trim();
            if !s.is_empty() {
                if !s.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                *value = s.parse().ok()?;
            }
        }
        Some(self.rates()?.estimate(counts))
    }

    fn validate(&self, saved: &Pricing, lang: Language) -> Result<(String, Rates), &'static str> {
        let id = self.model.query.trim();
        if self
            .original
            .as_deref()
            .is_some_and(|old| old != id || !saved.0.contains_key(old))
        {
            return Err(lang.t(
                "价格记录已变化，请重新打开",
                "Price changed. Reopen this row.",
            ));
        }
        if !model_name(id) {
            return Err(lang.t(
                "模型 ID 不可为空、含空格或非法字符；最多 512 字节",
                "Enter a valid model ID without spaces (max. 512 bytes)",
            ));
        }
        if self.original.as_deref() != Some(id) && saved.0.contains_key(id) {
            return Err(lang.t(
                "已有该模型的价格，请直接编辑",
                "Already priced. Edit the existing row.",
            ));
        }
        if self.original.is_none() && saved.0.len() >= MAX_MODELS {
            return Err(limit_error(lang));
        }
        let rates = self.rates().ok_or(lang.t(
            "四项单价均需填写 0 至 1000000，最多 8 位小数",
            "All four rates: 0–1000000, up to 8 decimal places",
        ))?;
        Ok((id.to_owned(), rates))
    }
}

#[derive(Default)]
enum Screen {
    #[default]
    List,
    Edit(Box<Draft>),
    Delete(String),
    Import(Vec<(String, Rates)>),
    Review(Vec<(String, Rates)>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Search,
    Model,
    Rate(usize),
    Tokens(usize),
}

#[derive(Default)]
pub(crate) struct PriceEditor {
    search: Line,
    filter: Filter,
    focus: Option<Field>,
    screen: Screen,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    history: Option<History>,
    scanning: Option<Arc<()>>,
    candidates: BTreeMap<String, Candidates>,
    picking: Option<String>,
    more: bool,
    scroll_grab: Option<f32>,
    discovery: Option<usize>,
    unmatched: Vec<String>,
    online: sync::Online,
}

impl PriceEditor {
    pub(crate) fn blur(&mut self) {
        self.close_screen();
        self.history = None;
        self.discovery = None;
        self.unmatched.clear();
        self.candidates.clear();
        self.online.status = None;
        if self.filter == Filter::Candidates {
            self.filter = Filter::All;
        }
    }

    fn close_screen(&mut self) {
        self.screen = Screen::List;
        self.focus = None;
        self.error = None;
        self.scanning = None;
        self.online.pending = None;
        self.picking = None;
        self.more = false;
        self.scroll_grab = None;
    }

    fn top(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn active(&mut self) -> Option<&mut Line> {
        match (self.focus?, &mut self.screen) {
            (Field::Search, Screen::List) => Some(&mut self.search),
            (Field::Model, Screen::Edit(d)) => {
                (d.original.is_none() && d.suggested.is_none()).then_some(&mut d.model)
            }
            (Field::Rate(i), Screen::Edit(d)) => d.rates.get_mut(i),
            (Field::Tokens(i), Screen::Edit(d)) => d.tokens.get_mut(i),
            _ => None,
        }
    }

    fn select(&mut self, field: Field) {
        self.focus = Some(field);
        if let Some(line) = self.active() {
            line.all = !line.query.is_empty();
        }
    }

    fn open(&mut self, id: String, rates: Option<Rates>) {
        self.open_draft(id, rates, true);
    }

    fn open_draft(&mut self, id: String, rates: Option<Rates>, review: bool) {
        self.close_screen();
        let new = id.is_empty();
        let candidate = self
            .candidates
            .get(&id)
            .filter(|_| review)
            .map(Candidates::chosen);
        let existing = rates.is_some();
        let baseline = candidate.map(|c| c.1.clone()).or(rates);
        let tokens = self
            .history
            .as_ref()
            .and_then(|h| h.rows.get(&id))
            .map(|counts| counts.map(|v| Line::from_text(v.to_string())))
            .unwrap_or_default();
        let draft = Draft {
            original: existing.then(|| id.clone()),
            suggested: candidate.map(|c| c.1.label(&c.0)),
            model: Line::from_text(id),
            rates: baseline
                .as_ref()
                .map(Rates::labels)
                .unwrap_or_else(|| ["".into(), "".into(), "0".into(), "0".into()])
                .map(Line::from_text),
            baseline,
            tokens,
        };
        self.screen = Screen::Edit(Box::new(draft));
        self.error = None;
        self.select(if new { Field::Model } else { Field::Rate(0) });
    }
}

impl Workspace {
    pub(crate) fn usage_prices(
        &mut self,
        history: History,
        model: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.navigate(Page::Settings, cx);
        self.section = Section::Pricing;
        self.prices.history = Some(history);
        self.prices.search = Line::default();
        self.prices.filter = Filter::All;
        if let Some(model) = model {
            let rates = self.prefs.pricing.0.get(&model).cloned();
            self.prices.open(model, rates);
        } else {
            self.prices.filter = Filter::Missing;
        }
        self.prices.top();
        cx.notify();
    }

    fn in_pricing(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Pricing
    }

    pub(crate) fn pricing_insert(&mut self, input: &str) -> bool {
        if !self.in_pricing() {
            return false;
        }
        let field = self.prices.focus;
        let max = if matches!(field, Some(Field::Search | Field::Model)) {
            512
        } else {
            32
        };
        let Some(line) = self.prices.active() else {
            return false;
        };
        let retained = if line.all { 0 } else { line.query.len() };
        if retained.saturating_add(input.len()) > max || input.chars().any(char::is_control) {
            self.prices.error = Some(
                self.t(
                    "仅支持单行输入，请检查长度",
                    "Enter one line within the length limit",
                )
                .into(),
            );
            return true;
        }
        line.insert(input, max);
        self.prices.error = None;
        if field == Some(Field::Search) {
            self.prices.online.pending = None;
            self.prices.top();
        }
        true
    }

    fn price_preview(&mut self, cx: &mut Context<Self>) {
        let raw = cx
            .read_from_clipboard()
            .and_then(|v| v.text())
            .unwrap_or_default();
        self.prices.close_screen();
        match self.prefs.pricing.preview(&raw, self.lang()) {
            Ok(items) => self.prices.screen = Screen::Import(items),
            Err(error) => self.prices.error = Some(error),
        }
        cx.notify();
    }

    fn commit_price(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        if self.prices.expired_review() {
            self.prices.error = Some(
                self.t(
                    "报价已过期，请取消后重新同步。",
                    "Quotes expired. Cancel and sync again.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let message = match self
            .prefs
            .pricing
            .apply(&self.prices.screen, self.prefs.lang)
        {
            Ok(message) => message,
            Err(message) => {
                self.prices.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.prices.after_apply(&self.prefs.pricing);
        if self.prices.filter == Filter::Candidates && self.prices.candidates.is_empty() {
            self.prices.filter = Filter::All;
        }
        self.save_provider_change(message.into(), cx);
        cx.notify();
    }

    pub(crate) fn pricing_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.in_pricing() {
            return false;
        }
        let name = key.key.as_str();
        let ctrl = key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt;
        let listing = matches!(self.prices.screen, Screen::List);
        if self.prices.more && name == "escape" {
            self.prices.more = false;
            cx.notify();
            return true;
        }
        if name == "escape" && self.prices.scanning.take().is_some() {
            cx.notify();
            return true;
        }
        if name == "escape" && self.prices.online.pending.take().is_some() {
            cx.notify();
            return true;
        }
        if let Some(id) = &self.prices.picking
            && let Some(options) = self.prices.candidates.get_mut(id)
        {
            let n = options.items.len();
            match name {
                "up" => options.selected = (options.selected + n - 1) % n,
                "down" => options.selected = (options.selected + 1) % n,
                "escape" | "enter" | "tab" => self.prices.picking = None,
                _ => return true,
            }
            cx.notify();
            return true;
        }
        match name {
            "escape" if !listing || self.prices.focus.is_some() || self.prices.error.is_some() => {
                if listing {
                    self.prices.search = Line::default();
                    self.prices.top();
                }
                self.prices.close_screen();
                self.preedit.clear();
            }
            "enter" if !listing => self.commit_price(cx),
            "s" if ctrl && matches!(self.prices.screen, Screen::Edit(_)) => self.commit_price(cx),
            "n" if ctrl && listing => self.prices.open(String::new(), None),
            "i" if ctrl && listing => self.price_preview(cx),
            "f" if ctrl && listing => self.prices.select(Field::Search),
            "tab" if listing => self.prices.select(Field::Search),
            "tab" if matches!(self.prices.screen, Screen::Edit(_)) => {
                let fields = [
                    Field::Model,
                    Field::Rate(0),
                    Field::Rate(1),
                    Field::Rate(2),
                    Field::Rate(3),
                    Field::Tokens(0),
                    Field::Tokens(1),
                    Field::Tokens(2),
                    Field::Tokens(3),
                ];
                let locked = matches!(&self.prices.screen, Screen::Edit(d) if d.original.is_some() || d.suggested.is_some());
                let fields = &fields[usize::from(locked)..];
                let current = fields
                    .iter()
                    .position(|&f| Some(f) == self.prices.focus)
                    .unwrap_or_default();
                let step = if key.modifiers.shift {
                    fields.len() - 1
                } else {
                    1
                };
                self.prices.select(fields[(current + step) % fields.len()]);
            }
            "enter" if self.prices.focus == Some(Field::Search) => {
                let (rows, _) = self.prices.discover(&self.prefs, self.prices.filter);
                if let Some(row) = rows.into_iter().next() {
                    self.prices.open_draft(
                        row.id,
                        row.rates,
                        self.prices.filter == Filter::Candidates,
                    );
                }
            }
            _ => {
                let Some(line) = self.prices.active() else {
                    return !listing;
                };
                match name {
                    "a" if ctrl => line.all = !line.query.is_empty(),
                    "v" if ctrl => self.paste(cx),
                    "c" if ctrl && line.all => {
                        cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()))
                    }
                    "left" | "right" | "home" | "end" | "delete" | "backspace" => {
                        line.edit(name);
                        self.prices.error = None;
                        if listing {
                            self.prices.online.pending = None;
                            self.prices.top();
                        }
                    }
                    _ => return key.modifiers.control,
                }
            }
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests;
