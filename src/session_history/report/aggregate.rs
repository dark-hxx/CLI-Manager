//! 纯内存统计聚合：时间窗口与上期对比、趋势分组、排行、请求日志分页查询。
use super::extract::{AnalyticsDataset, SourceId, UsageEvent};
use crate::{model::Language, pricing::Pricing, session_history::reader};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
};

pub(super) const REQUEST_PAGE_SIZE: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowMode {
    Day,
    Week,
    Month,
    Year,
    Custom,
}

/// 趋势图一根柱子代表的时长，随窗口长度变化，柱数始终可读。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrendUnit {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

/// 概览可切换的主指标，决定趋势图内容和各排行的顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Metric {
    Cost,
    Tokens,
    Sessions,
    CacheHit,
}

/// 左闭右开的毫秒区间。
pub(super) type Span = (i64, i64);

#[derive(Clone, Debug)]
pub(super) struct DateBounds {
    pub start_ms: i64,
    pub end_ms: i64,
    pub start_date: Date,
    pub end_date: Date,
}

impl DateBounds {
    pub(super) fn days(&self) -> i64 {
        self.start_date
            .until(self.end_date)
            .map_or(1, |s| i64::from(s.get_days()).max(0) + 1)
    }

    fn unit(&self) -> TrendUnit {
        match self.days() {
            ..=1 => TrendUnit::Hour,
            2..=45 => TrendUnit::Day,
            46..=180 => TrendUnit::Week,
            181..=1100 => TrendUnit::Month,
            _ => TrendUnit::Year,
        }
    }
}

/// 用于对比的上一周期，首尾都包含在内。
#[derive(Clone, Debug)]
pub(super) struct Previous {
    pub start_ms: i64,
    pub end_ms: i64,
    pub start_date: Date,
    pub end_date: Date,
    /// 当前窗口还没结束，只取了相同的已过时长。
    pub partial: bool,
}

#[derive(Clone, Debug)]
pub(super) struct TimeWindow {
    pub mode: WindowMode,
    pub day: Date,
    pub month: (i16, i8),
    pub year: i16,
    pub custom_start: String,
    pub custom_end: String,
}

impl Default for TimeWindow {
    fn default() -> Self {
        let today = jiff::Zoned::now().date();
        let start = today
            .checked_sub(jiff::Span::new().days(6))
            .unwrap_or(today);
        Self {
            mode: WindowMode::Week,
            day: today,
            month: (today.year(), today.month()),
            year: today.year(),
            custom_start: start.to_string(),
            custom_end: today.to_string(),
        }
    }
}

pub(super) fn parse_date(raw: &str) -> Option<Date> {
    let s = raw.trim();
    if s.len() != 10 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let y: i16 = s[0..4].parse().ok()?;
    let m: i8 = s[5..7].parse().ok()?;
    let d: i8 = s[8..10].parse().ok()?;
    Date::new(y, m, d).ok()
}

pub(super) fn date_bounds_ms(start: Date, end: Date) -> Option<(i64, i64)> {
    let tz = TimeZone::system();
    let s = start.at(0, 0, 0, 0).to_zoned(tz.clone()).ok()?;
    let next = end.checked_add(jiff::Span::new().days(1)).ok()?;
    let e = next.at(0, 0, 0, 0).to_zoned(tz).ok()?;
    Some((
        s.timestamp().as_millisecond(),
        e.timestamp().as_millisecond().saturating_sub(1),
    ))
}

impl TimeWindow {
    pub(super) fn step(&mut self, delta: i32) {
        match self.mode {
            WindowMode::Day => {
                if let Ok(d) = self.day.checked_add(jiff::Span::new().days(delta as i64)) {
                    self.day = d;
                }
            }
            WindowMode::Month => {
                let mut total = self.month.0 as i32 * 12 + (self.month.1 as i32 - 1) + delta;
                if total < 2000 * 12 {
                    total = 2000 * 12;
                }
                self.month = ((total / 12) as i16, (total % 12 + 1) as i8);
            }
            WindowMode::Year => {
                self.year = self.year.saturating_add(delta as i16).clamp(2000, 9999);
            }
            WindowMode::Week | WindowMode::Custom => {}
        }
    }

    pub(super) fn bounds(&self, lang: Language) -> Result<DateBounds, &'static str> {
        let (start, end) = match self.mode {
            WindowMode::Day => (self.day, self.day),
            WindowMode::Week => {
                let today = jiff::Zoned::now().date();
                let start = today
                    .checked_sub(jiff::Span::new().days(6))
                    .unwrap_or(today);
                (start, today)
            }
            WindowMode::Month => {
                let start = Date::new(self.month.0, self.month.1, 1)
                    .map_err(|_| lang.t("月份无效", "Invalid month"))?;
                let end = start
                    .checked_add(jiff::Span::new().days(start.days_in_month() as i64 - 1))
                    .map_err(|_| lang.t("月份无效", "Invalid month"))?;
                (start, end)
            }
            WindowMode::Year => {
                let start =
                    Date::new(self.year, 1, 1).map_err(|_| lang.t("年份无效", "Invalid year"))?;
                let end =
                    Date::new(self.year, 12, 31).map_err(|_| lang.t("年份无效", "Invalid year"))?;
                (start, end)
            }
            WindowMode::Custom => {
                if self.custom_start.trim().is_empty() || self.custom_end.trim().is_empty() {
                    return Err(lang.t("请选择开始日期和结束日期", "Enter start and end dates"));
                }
                let s = parse_date(&self.custom_start).ok_or_else(|| {
                    lang.t(
                        "日期格式无效（YYYY-MM-DD）",
                        "Invalid date format (YYYY-MM-DD)",
                    )
                })?;
                let e = parse_date(&self.custom_end).ok_or_else(|| {
                    lang.t(
                        "日期格式无效（YYYY-MM-DD）",
                        "Invalid date format (YYYY-MM-DD)",
                    )
                })?;
                if e < s {
                    return Err(lang.t(
                        "结束日期不能早于开始日期",
                        "End date cannot precede start date",
                    ));
                }
                (s, e)
            }
        };
        let (start_ms, end_ms) = date_bounds_ms(start, end)
            .ok_or_else(|| lang.t("日期范围超出限制", "Date out of range"))?;
        Ok(DateBounds {
            start_ms,
            end_ms,
            start_date: start,
            end_date: end,
        })
    }

    /// 紧邻的上一周期。窗口仍在进行时只取到相同的已过时长，避免拿半天比整天。
    pub(super) fn previous(&self, bounds: &DateBounds, now: &jiff::Zoned) -> Option<Previous> {
        let now_ms = now.timestamp().as_millisecond();
        if now_ms < bounds.start_ms {
            return None;
        }
        let span = jiff::Span::new();
        let back = match self.mode {
            WindowMode::Day => span.days(1),
            WindowMode::Week => span.days(7),
            WindowMode::Month => span.months(1),
            WindowMode::Year => span.years(1),
            WindowMode::Custom => span.days(bounds.days()),
        };
        let tz = TimeZone::system();
        let start_date = bounds.start_date.checked_sub(back).ok()?;
        let mut previous = Previous {
            start_ms: day_start_ms(start_date, &tz)?,
            end_ms: bounds.start_ms - 1,
            start_date,
            end_date: bounds.start_date.yesterday().ok()?,
            partial: false,
        };
        if now_ms <= bounds.end_ms {
            let passed = bounds.start_date.until(now.date()).ok()?;
            let date = start_date.checked_add(passed).ok()?;
            let at = date.to_datetime(now.time()).to_zoned(tz).ok()?;
            let at = at.timestamp().as_millisecond();
            if at < previous.end_ms {
                previous.end_ms = at;
                previous.end_date = date;
                previous.partial = true;
            }
        }
        Some(previous)
    }

    /// 筛选条上显示的当前范围；自定义模式由两个日期框表示。
    pub(super) fn range_label(&self, bounds: &DateBounds) -> String {
        match self.mode {
            WindowMode::Day => bounds.start_date.to_string(),
            WindowMode::Month => format!("{}-{:02}", self.month.0, self.month.1),
            WindowMode::Year => self.year.to_string(),
            WindowMode::Week | WindowMode::Custom => md_range(bounds.start_date, bounds.end_date),
        }
    }
}

fn day_start_ms(date: Date, tz: &TimeZone) -> Option<i64> {
    let start = date.at(0, 0, 0, 0).to_zoned(tz.clone()).ok()?;
    Some(start.timestamp().as_millisecond())
}

pub(super) fn md_range(start: Date, end: Date) -> String {
    if start == end {
        short_md(start)
    } else {
        format!("{}–{}", short_md(start), short_md(end))
    }
}

pub(super) fn short_md(date: Date) -> String {
    format!("{:02}/{:02}", date.month(), date.day())
}

pub(super) fn weekday_short(date: Date, lang: Language) -> &'static str {
    let idx = date.weekday().to_monday_zero_offset();
    if lang == Language::Chinese {
        ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][idx as usize]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][idx as usize]
    }
}

pub(super) fn month_short(date: Date, lang: Language) -> String {
    if lang == Language::Chinese {
        return format!("{}月", date.month());
    }
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][date.month() as usize - 1]
        .into()
}

/// 汇总费用。有用量、存在未定价模型且金额为 0 时显示「—」，避免误读成免费。
pub(super) fn cost_label(cost_e14: u128, tokens: u64, unpriced_tokens: u64) -> String {
    if cost_e14 == 0 && tokens > 0 && unpriced_tokens > 0 {
        "—".into()
    } else {
        Pricing::format_usd_e14(cost_e14)
    }
}

/// 项目键的显示名，只翻译「未知项目」这个占位键。
pub(super) fn project_name(key: &str, lang: Language) -> &str {
    if key == super::extract::UNKNOWN_PROJECT {
        lang.t("未知项目", "Unknown project")
    } else {
        key
    }
}

/// 中转路由写法 `路由--模型` 拆为（模型，路由）；其它名称原样返回。
pub(super) fn split_model(model: &str) -> (&str, Option<&str>) {
    match model.split_once("--") {
        Some((route, name)) if !route.is_empty() && !name.is_empty() => (name, Some(route)),
        _ => (model, None),
    }
}

/// 占比标签：非零但不足 1% 时不四舍五入成 0%。
pub(super) fn share_label(pct: f64) -> String {
    if pct > 0. && pct < 1. {
        "<1%".into()
    } else {
        format!("{pct:.0}%")
    }
}

pub(super) fn compact_count(value: u64) -> String {
    if value >= 1_000_000_000 {
        format!("{:.2}B", value as f64 / 1_000_000_000.0)
    } else if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

/// 表格用：一万以内写全，以上压到最多三位有效数字。
pub(super) fn table_count(value: u64) -> String {
    if value < 10_000 {
        return comma_count(u128::from(value));
    }
    let (unit, suffix) = match value {
        ..999_500 => (1e3, "K"),
        ..999_500_000 => (1e6, "M"),
        _ => (1e9, "B"),
    };
    let scaled = value as f64 / unit;
    if scaled < 99.95 {
        format!("{scaled:.1}{suffix}")
    } else {
        format!("{scaled:.0}{suffix}")
    }
}

pub(super) fn comma_count(value: u128) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(super) fn format_pct(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        "0%".into()
    } else {
        format!("{value:.1}%")
    }
}

pub(super) fn format_datetime_ms(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let Ok(ts) = Timestamp::from_millisecond(ms) else {
        return "—".into();
    };
    let z = ts.to_zoned(TimeZone::system());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        z.year(),
        z.month(),
        z.day(),
        z.hour(),
        z.minute(),
        z.second()
    )
}

pub(super) fn format_hhmm(z: &jiff::Zoned) -> String {
    format!("{:02}:{:02}", z.hour(), z.minute())
}

pub(super) fn cache_hit_rate(tokens: [u64; 4]) -> f64 {
    let context = tokens[0]
        .saturating_add(tokens[2])
        .saturating_add(tokens[3]);
    if context == 0 {
        0.0
    } else {
        tokens[2] as f64 / context as f64
    }
}

pub(super) fn calc_heat_level(value: f64, max: f64) -> u8 {
    if value <= 0. || max <= 0. {
        return 0;
    }
    let ratio = value / max;
    if ratio < 0.25 {
        1
    } else if ratio < 0.5 {
        2
    } else if ratio < 0.75 {
        3
    } else {
        4
    }
}

pub(super) struct OverviewFilter {
    pub source: Option<SourceId>,
    pub project_path: Option<PathBuf>,
    pub project_key: Option<String>,
    pub model_query: String,
    /// 从排行里点选的模型要求全名一致，手动输入的按包含匹配。
    pub model_exact: bool,
    pub bounds: DateBounds,
    pub previous: Option<Previous>,
    /// 点选的时段，只影响明细部分。
    pub selected: Option<Span>,
    /// 用户选过的主指标；没选过时按现有数据挑一个有内容的。
    pub metric: Option<Metric>,
}

impl OverviewFilter {
    fn accepts(&self, source: SourceId, path: Option<&PathBuf>, key: &str) -> bool {
        if self.source.is_some_and(|s| s != source) {
            return false;
        }
        if let Some(target) = &self.project_path {
            return path.is_some_and(|p| reader::same_directory(p, target));
        }
        self.project_key.as_deref().is_none_or(|k| k == key)
    }
}

/// 一段时间的合计，当前窗口与上一周期共用。
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Totals {
    pub tokens: [u64; 4],
    pub cost_e14: u128,
    pub sessions: usize,
}

impl Totals {
    fn add(&mut self, tokens: [u64; 4], cost: Option<u128>) {
        for (dst, n) in self.tokens.iter_mut().zip(tokens) {
            *dst = dst.saturating_add(n);
        }
        self.cost_e14 = self.cost_e14.saturating_add(cost.unwrap_or(0));
    }

    pub(super) fn total_tokens(&self) -> u64 {
        self.tokens
            .iter()
            .fold(0, |sum, n| u64::saturating_add(sum, *n))
    }

    /// 指标数值：费用为美元，命中率为百分数；没有上下文 Token 时没有命中率。
    pub(super) fn value(&self, metric: Metric) -> Option<f64> {
        match metric {
            Metric::Cost => Some(self.cost_e14 as f64 / 1e14),
            Metric::Tokens => Some(self.total_tokens() as f64),
            Metric::Sessions => Some(self.sessions as f64),
            Metric::CacheHit => (self.tokens[0] | self.tokens[2] | self.tokens[3] != 0)
                .then(|| cache_hit_rate(self.tokens) * 100.),
        }
    }
}

/// 与上期相比的变化。命中率按百分点比较，其余按比例；上期为零时没有可比的比例。
pub(super) fn change_label(
    metric: Metric,
    now: f64,
    before: f64,
    lang: Language,
) -> Option<String> {
    let arrow = if now > before { "↑" } else { "↓" };
    let gap = (now - before).abs();
    let flat = || Some(lang.t("持平", "no change").to_owned());
    if metric == Metric::CacheHit {
        return if gap < 0.05 {
            flat()
        } else {
            Some(format!("{arrow} {gap:.1} {}", lang.t("百分点", "pts")))
        };
    }
    if before <= 0. {
        return None;
    }
    let ratio = gap / before;
    if ratio < 0.005 {
        flat()
    } else if ratio >= 10. {
        Some(format!("{arrow} {:.0}{}", now / before, lang.t(" 倍", "×")))
    } else {
        Some(format!("{arrow} {:.0}%", ratio * 100.))
    }
}

#[derive(Clone, Debug)]
pub(super) struct TrendBucket {
    pub span: Span,
    pub date: Date,
    pub axis_label: String,
    pub title: String,
    pub totals: Totals,
}

/// 排行中的一项。`cost_e14` 为空表示有用量但没有单价。
#[derive(Clone, Debug)]
pub(super) struct Rank<T> {
    pub item: T,
    pub tokens: u64,
    pub cost_e14: Option<u128>,
    pub sessions: usize,
    pub share: f64,
}

#[derive(Clone, Debug)]
pub(super) struct ProjectRef {
    pub path: Option<PathBuf>,
    pub key: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HourBucket {
    pub requests: usize,
    pub tokens: u64,
    pub sessions: usize,
}

#[derive(Clone, Debug)]
pub(super) struct SessionRow {
    pub entry_id: u64,
    pub source: SourceId,
    pub title: String,
    pub project_key: String,
    pub updated_ms: i64,
    pub messages: usize,
    pub tokens: u64,
    pub cost_e14: Option<u128>,
}

#[derive(Clone, Debug)]
pub(super) struct OverviewSnapshot {
    pub unit: TrendUnit,
    pub metric: Metric,
    /// 排行依据：命中率没有可累加的份额，改用 Token。
    pub rank_by: Metric,
    pub totals: Totals,
    /// 上一周期合计；本地日志没有完整覆盖上一周期时为空。
    pub previous: Option<Totals>,
    pub unpriced_tokens: u64,
    pub unpriced_models: Vec<String>,
    pub total_messages: usize,
    pub unmeasured_sessions: usize,
    pub only_unmeasured: bool,
    pub trend: Vec<TrendBucket>,
    /// 逐日用量，只在趋势图按周或按月合并时提供。
    pub calendar: Vec<TrendBucket>,
    pub selected: Option<Span>,
    pub selected_title: String,
    // 以下只统计选中的时段，没有选中时为整个窗口。
    pub parts: [u64; 4],
    pub projects: Vec<Rank<ProjectRef>>,
    pub models: Vec<Rank<String>>,
    pub sources: Vec<Rank<SourceId>>,
    pub hourly: [HourBucket; 24],
    pub peak_hour: Option<usize>,
    pub sessions: Vec<SessionRow>,
}

/// 连续的时间分桶。会话按桶去重，同一会话跨桶时各计一次。
struct Axis {
    buckets: Vec<TrendBucket>,
    sessions: Vec<HashSet<u64>>,
}

impl Axis {
    /// 预先补齐全部分桶，空闲时段也占位。首尾按窗口截断。
    fn new(bounds: &DateBounds, unit: TrendUnit, lang: Language) -> Self {
        const LIMIT: usize = 400;
        let tz = TimeZone::system();
        let day = |n: i64| jiff::Span::new().days(n);
        let mut starts = Vec::<(i64, Date, i8)>::new();
        if unit == TrendUnit::Hour {
            for h in 0..24i8 {
                if let Ok(z) = bounds.start_date.at(h, 0, 0, 0).to_zoned(tz.clone()) {
                    starts.push((z.timestamp().as_millisecond(), bounds.start_date, h));
                }
            }
            // 夏令时跳过的钟点会落在同一时刻。
            starts.dedup_by_key(|s| s.0);
        } else {
            let mut cursor = Some(bounds.start_date);
            while let Some(date) = cursor.filter(|d| *d <= bounds.end_date && starts.len() < LIMIT)
            {
                if let Some(ms) = day_start_ms(date, &tz) {
                    starts.push((ms, date, 0));
                }
                let next = match unit {
                    TrendUnit::Hour | TrendUnit::Day => date.checked_add(day(1)),
                    TrendUnit::Week => {
                        date.checked_add(day(7 - i64::from(date.weekday().to_monday_zero_offset())))
                    }
                    TrendUnit::Month => date.last_of_month().tomorrow(),
                    TrendUnit::Year => date.last_of_year().tomorrow(),
                };
                cursor = next.ok();
            }
        }
        let years = bounds.start_date.year() != bounds.end_date.year();
        let buckets: Vec<_> = starts
            .iter()
            .enumerate()
            .map(|(i, &(ms, date, hour))| {
                let next = starts.get(i + 1);
                let last = next
                    .and_then(|n| n.1.yesterday().ok())
                    .unwrap_or(bounds.end_date);
                let (axis_label, title) = match unit {
                    TrendUnit::Hour => (format!("{hour:02}"), format!("{hour:02}:00")),
                    TrendUnit::Day => (
                        short_md(date),
                        format!("{} {}", short_md(date), weekday_short(date, lang)),
                    ),
                    TrendUnit::Week => (short_md(date), md_range(date, last)),
                    TrendUnit::Month => (
                        if years {
                            format!("{:02}/{:02}", date.year() % 100, date.month())
                        } else {
                            month_short(date, lang)
                        },
                        if date.day() != 1 || last != date.last_of_month() {
                            md_range(date, last)
                        } else if lang == Language::Chinese {
                            format!("{} 年 {} 月", date.year(), date.month())
                        } else {
                            format!("{} {}", month_short(date, lang), date.year())
                        },
                    ),
                    TrendUnit::Year => {
                        let year = date.year().to_string();
                        (year.clone(), year)
                    }
                };
                TrendBucket {
                    span: (ms, next.map_or(bounds.end_ms + 1, |n| n.0)),
                    date,
                    axis_label,
                    title,
                    totals: Totals::default(),
                }
            })
            .collect();
        Self {
            sessions: vec![HashSet::new(); buckets.len()],
            buckets,
        }
    }

    fn slot(&self, ms: i64) -> Option<usize> {
        let i = self
            .buckets
            .partition_point(|b| b.span.0 <= ms)
            .checked_sub(1)?;
        (ms < self.buckets[i].span.1).then_some(i)
    }

    fn add(&mut self, ms: i64, session: u64, usage: Option<([u64; 4], Option<u128>)>) {
        if let Some(i) = self.slot(ms) {
            self.sessions[i].insert(session);
            if let Some((tokens, cost)) = usage {
                self.buckets[i].totals.add(tokens, cost);
            }
        }
    }

    fn finish(mut self) -> Vec<TrendBucket> {
        for (bucket, sessions) in self.buckets.iter_mut().zip(self.sessions) {
            bucket.totals.sessions = sessions.len();
        }
        self.buckets
    }
}

#[derive(Default)]
struct Tally {
    tokens: u64,
    cost_e14: u128,
    priced: bool,
    sessions: HashSet<u64>,
}

impl Tally {
    fn add(&mut self, session: u64, tokens: u64, cost: Option<u128>) {
        self.tokens = self.tokens.saturating_add(tokens);
        self.cost_e14 = self.cost_e14.saturating_add(cost.unwrap_or(0));
        self.priced |= cost.is_some();
        self.sessions.insert(session);
    }

    fn cost(&self) -> Option<u128> {
        (self.priced || self.tokens == 0).then_some(self.cost_e14)
    }
}

/// 按指标从高到低排列，并算出各项占合计的比例。
fn rank<T>(items: impl IntoIterator<Item = (T, Tally)>, by: Metric) -> Vec<Rank<T>> {
    let mut rows: Vec<_> = items
        .into_iter()
        .filter(|(_, t)| by == Metric::Sessions || t.tokens > 0)
        .map(|(item, t)| Rank {
            item,
            tokens: t.tokens,
            cost_e14: t.cost(),
            sessions: t.sessions.len(),
            share: 0.,
        })
        .collect();
    let measure = |r: &Rank<T>| match by {
        Metric::Cost => r.cost_e14.unwrap_or(0),
        Metric::Sessions => r.sessions as u128,
        Metric::Tokens | Metric::CacheHit => u128::from(r.tokens),
    };
    rows.sort_by_key(|r| std::cmp::Reverse((measure(r), r.tokens, r.sessions)));
    let total = rows.iter().map(measure).sum::<u128>().max(1) as f64;
    for r in &mut rows {
        r.share = measure(r) as f64 / total;
    }
    rows
}

pub(super) fn build_overview(
    dataset: &AnalyticsDataset,
    filter: &OverviewFilter,
    pricing: &Pricing,
    lang: Language,
) -> OverviewSnapshot {
    let tz = TimeZone::system();
    let mq = filter.model_query.trim().to_ascii_lowercase();
    let model_hit = |model: &str| {
        mq.is_empty()
            || if filter.model_exact {
                model.eq_ignore_ascii_case(&mq)
            } else {
                model.to_ascii_lowercase().contains(&mq)
            }
    };
    let bounds = &filter.bounds;
    let unit = bounds.unit();
    let mut trend = Axis::new(bounds, unit, lang);
    let mut calendar = (matches!(unit, TrendUnit::Week | TrendUnit::Month) && bounds.days() <= 400)
        .then(|| Axis::new(bounds, TrendUnit::Day, lang));

    // 选中的时段必须仍在图上；换了窗口或数据后自动失效。
    let picked = filter.selected.and_then(|span| {
        trend
            .buckets
            .iter()
            .chain(calendar.iter().flat_map(|c| &c.buckets))
            .find(|b| b.span == span)
            .map(|b| (span, b.title.clone()))
    });
    let selected = picked.as_ref().map(|(span, _)| *span);
    let (from, to) = selected.unwrap_or((bounds.start_ms, bounds.end_ms + 1));
    let in_detail = |ms: i64| (from..to).contains(&ms);

    let mut totals = Totals::default();
    let mut unpriced_tokens = 0u64;
    let mut unpriced_models = BTreeSet::<&str>::new();
    let mut measured = HashSet::<u64>::new();
    let mut before = Totals::default();
    let mut before_sessions = HashSet::<u64>::new();
    let mut first_seen = BTreeMap::<SourceId, i64>::new();
    let mut active_sources = BTreeSet::<SourceId>::new();

    let mut parts = [0u64; 4];
    let mut projects = BTreeMap::<&str, (Option<&PathBuf>, Tally)>::new();
    let mut models = BTreeMap::<&str, Tally>::new();
    let mut sources = BTreeMap::<SourceId, Tally>::new();
    let mut by_session = HashMap::<u64, Tally>::new();
    let mut hourly = [HourBucket::default(); 24];
    let mut hourly_sessions: [HashSet<u64>; 24] = std::array::from_fn(|_| HashSet::new());
    let hour_of = |ms: i64| {
        let ts = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
        ts.to_zoned(tz.clone()).hour().clamp(0, 23) as usize
    };

    for ev in &dataset.events {
        let ms = ev.timestamp_ms;
        let seen = first_seen.entry(ev.source).or_insert(ms);
        *seen = (*seen).min(ms);
        let current = (bounds.start_ms..=bounds.end_ms).contains(&ms);
        let earlier = filter
            .previous
            .as_ref()
            .is_some_and(|p| (p.start_ms..=p.end_ms).contains(&ms));
        if !(current || earlier)
            || !filter.accepts(ev.source, ev.project_path.as_ref(), &ev.project_key)
            || !model_hit(&ev.model)
        {
            continue;
        }
        let cost = pricing.model_cost_e14(&ev.model, ev.tokens);
        if !current {
            before.add(ev.tokens, cost);
            before_sessions.insert(ev.entry_id);
            continue;
        }
        let sum = ev.total_tokens();
        totals.add(ev.tokens, cost);
        measured.insert(ev.entry_id);
        active_sources.insert(ev.source);
        if cost.is_none() {
            unpriced_tokens = unpriced_tokens.saturating_add(sum);
            if !ev.model.is_empty() {
                unpriced_models.insert(&ev.model);
            }
        }
        let usage = Some((ev.tokens, cost));
        trend.add(ms, ev.entry_id, usage);
        if let Some(days) = &mut calendar {
            days.add(ms, ev.entry_id, usage);
        }
        if !in_detail(ms) {
            continue;
        }
        for (dst, n) in parts.iter_mut().zip(ev.tokens) {
            *dst = dst.saturating_add(n);
        }
        projects
            .entry(&ev.project_key)
            .or_insert_with(|| (ev.project_path.as_ref(), Tally::default()))
            .1
            .add(ev.entry_id, sum, cost);
        models
            .entry(&ev.model)
            .or_default()
            .add(ev.entry_id, sum, cost);
        sources
            .entry(ev.source)
            .or_default()
            .add(ev.entry_id, sum, cost);
        by_session
            .entry(ev.entry_id)
            .or_default()
            .add(ev.entry_id, sum, cost);
        let h = hour_of(ms);
        hourly[h].requests += 1;
        hourly[h].tokens = hourly[h].tokens.saturating_add(sum);
        hourly_sessions[h].insert(ev.entry_id);
    }

    // 没有用量记录的会话按最后更新时间计入会话数。
    let mut all_sessions = measured.clone();
    let mut total_messages = 0usize;
    let mut facts = HashMap::<u64, &super::extract::SessionFact>::new();
    for sess in &dataset.sessions {
        let id = sess.entry_id;
        let ms = sess.updated_ms;
        let matched = filter.accepts(sess.source, sess.project_path.as_ref(), &sess.project_key);
        if matched
            && filter
                .previous
                .as_ref()
                .is_some_and(|p| (p.start_ms..=p.end_ms).contains(&ms))
            && mq.is_empty()
        {
            before_sessions.insert(id);
        }
        let touched = matched
            && (bounds.start_ms..=bounds.end_ms).contains(&ms)
            && (mq.is_empty() || measured.contains(&id));
        if !touched && !measured.contains(&id) {
            continue;
        }
        all_sessions.insert(id);
        if facts.insert(id, sess).is_none() {
            total_messages = total_messages.saturating_add(sess.message_count);
        }
        if !touched {
            continue;
        }
        trend.add(ms, id, None);
        if let Some(days) = &mut calendar {
            days.add(ms, id, None);
        }
        if !in_detail(ms) {
            continue;
        }
        by_session.entry(id).or_default();
        hourly_sessions[hour_of(ms)].insert(id);
        if !sess.has_measured_usage {
            projects
                .entry(&sess.project_key)
                .or_insert_with(|| (sess.project_path.as_ref(), Tally::default()))
                .1
                .add(id, 0, None);
            sources.entry(sess.source).or_default().add(id, 0, None);
        }
    }

    totals.sessions = all_sessions.len();
    before.sessions = before_sessions.len();
    let total_tokens = totals.total_tokens();
    let unmeasured_sessions = totals.sessions.saturating_sub(measured.len());
    let only_unmeasured = totals.sessions > 0 && measured.is_empty();
    // 有的 CLI 会定期清理旧日志；上一周期没有完整保留时，对比只会得出虚高的增长。
    let previous = filter
        .previous
        .as_ref()
        .filter(|p| {
            active_sources
                .iter()
                .all(|s| first_seen.get(s).is_some_and(|ms| *ms <= p.start_ms))
        })
        .map(|_| before);

    let metric = filter.metric.unwrap_or(if totals.cost_e14 > 0 {
        Metric::Cost
    } else if total_tokens > 0 {
        Metric::Tokens
    } else {
        Metric::Sessions
    });
    let rank_by = if metric == Metric::CacheHit {
        Metric::Tokens
    } else {
        metric
    };

    for (bucket, sessions) in hourly.iter_mut().zip(hourly_sessions) {
        bucket.sessions = sessions.len();
    }
    let peak_hour = (0..24)
        .max_by_key(|&i| (hourly[i].requests, hourly[i].sessions, hourly[i].tokens))
        .filter(|&i| hourly[i].sessions > 0);

    let mut sessions: Vec<_> = by_session
        .into_iter()
        .filter_map(|(id, tally)| {
            let sess = facts.get(&id)?;
            Some(SessionRow {
                entry_id: id,
                source: sess.source,
                title: sess.title.clone(),
                project_key: sess.project_key.clone(),
                updated_ms: sess.updated_ms,
                messages: sess.message_count,
                tokens: tally.tokens,
                cost_e14: tally.cost().filter(|_| tally.tokens > 0),
            })
        })
        .collect();
    sessions.sort_unstable_by_key(|s| {
        let lead = match rank_by {
            Metric::Cost => s.cost_e14.unwrap_or(0),
            Metric::Tokens | Metric::CacheHit => u128::from(s.tokens),
            Metric::Sessions => 0,
        };
        let usage = if rank_by == Metric::Sessions {
            0
        } else {
            s.tokens
        };
        std::cmp::Reverse((lead, usage, s.updated_ms, s.entry_id))
    });

    OverviewSnapshot {
        unit,
        metric,
        rank_by,
        totals,
        previous,
        unpriced_tokens,
        unpriced_models: unpriced_models.into_iter().map(str::to_owned).collect(),
        total_messages,
        unmeasured_sessions,
        only_unmeasured,
        trend: trend.finish(),
        calendar: calendar.map(Axis::finish).unwrap_or_default(),
        selected,
        selected_title: picked.map(|(_, title)| title).unwrap_or_default(),
        parts,
        projects: rank(
            projects.into_iter().map(|(key, (path, tally))| {
                let item = ProjectRef {
                    path: path.cloned(),
                    key: key.to_owned(),
                };
                (item, tally)
            }),
            rank_by,
        ),
        models: rank(
            models.into_iter().map(|(m, tally)| (m.to_owned(), tally)),
            rank_by,
        ),
        sources: rank(sources, rank_by),
        hourly,
        peak_hour,
        sessions,
    }
}

pub(super) struct RequestLogFilter {
    pub source: Option<SourceId>,
    pub project_query: String,
    pub project_path: Option<PathBuf>,
    pub model_query: String,
    pub session_query: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub page: usize,
}

#[derive(Clone, Debug)]
pub(super) struct RequestLogRow {
    pub event: UsageEvent,
    pub cost_e14: Option<u128>,
}

#[derive(Clone, Debug)]
pub(super) struct RequestLogsPage {
    pub total_records: usize,
    pub total_tokens: u64,
    pub cache_hit_pct: f64,
    pub total_cost_e14: u128,
    pub unpriced_tokens: u64,
    pub page: usize,
    pub total_pages: usize,
    pub rows: Vec<RequestLogRow>,
}

pub(super) fn build_request_logs(
    dataset: &AnalyticsDataset,
    filter: &RequestLogFilter,
    pricing: &Pricing,
) -> RequestLogsPage {
    let pq = filter.project_query.trim().to_ascii_lowercase();
    let mq = filter.model_query.trim().to_ascii_lowercase();
    let sq = filter.session_query.trim().to_ascii_lowercase();

    let mut tokens_sum = [0u64; 4];
    let mut total_cost_e14 = 0u128;
    let mut unpriced_tokens = 0u64;
    let mut matched = Vec::<(&UsageEvent, Option<u128>)>::new();

    for ev in &dataset.events {
        if ev.timestamp_ms < filter.start_ms || ev.timestamp_ms > filter.end_ms {
            continue;
        }
        if filter.source.is_some_and(|s| s != ev.source) {
            continue;
        }
        if let Some(target_path) = filter.project_path.as_ref() {
            if !ev
                .project_path
                .as_ref()
                .is_some_and(|p| reader::same_directory(p, target_path))
            {
                continue;
            }
        } else if !pq.is_empty() {
            let path_hit = ev
                .project_path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().to_ascii_lowercase().contains(&pq));
            if !ev.project_key.to_ascii_lowercase().contains(&pq) && !path_hit {
                continue;
            }
        }
        if !mq.is_empty() && !ev.model.to_ascii_lowercase().contains(&mq) {
            continue;
        }
        if !sq.is_empty() {
            let hit = ev.native_id.to_ascii_lowercase().contains(&sq)
                || ev.session_title.to_ascii_lowercase().contains(&sq)
                || ev.project_key.to_ascii_lowercase().contains(&sq);
            if !hit {
                continue;
            }
        }
        let cost = pricing.model_cost_e14(&ev.model, ev.tokens);
        let sum = ev.total_tokens();
        for (dst, n) in tokens_sum.iter_mut().zip(ev.tokens) {
            *dst = dst.saturating_add(n);
        }
        if let Some(c) = cost {
            total_cost_e14 = total_cost_e14.saturating_add(c);
        } else {
            unpriced_tokens = unpriced_tokens.saturating_add(sum);
        }
        matched.push((ev, cost));
    }

    let total_records = matched.len();
    let total_pages = total_records.div_ceil(REQUEST_PAGE_SIZE).max(1);
    let page = filter.page.min(total_pages - 1);
    let start = page * REQUEST_PAGE_SIZE;
    let end = (start + REQUEST_PAGE_SIZE).min(total_records);

    let slice = &matched[start..end];
    let rows = slice
        .iter()
        .map(|(ev, cost)| RequestLogRow {
            event: (*ev).clone(),
            cost_e14: *cost,
        })
        .collect();

    RequestLogsPage {
        total_records,
        total_tokens: tokens_sum.into_iter().sum(),
        cache_hit_pct: cache_hit_rate(tokens_sum) * 100.0,
        total_cost_e14,
        unpriced_tokens,
        page,
        total_pages,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::super::extract::SessionFact;
    use super::*;

    #[test]
    fn labels_split_routes_and_hide_misleading_zero_cost() {
        assert_eq!(
            project_name(super::super::extract::UNKNOWN_PROJECT, Language::English),
            "Unknown project"
        );
        assert_eq!(project_name("demo", Language::English), "demo");
        assert_eq!(
            split_model("ccs-claude-claude--claude-opus-5-5"),
            ("claude-opus-5-5", Some("ccs-claude-claude"))
        );
        assert_eq!(split_model("gpt-5"), ("gpt-5", None));
        assert_eq!(split_model("--x"), ("--x", None));
        assert_eq!(cost_label(0, 10, 10), "—");
        assert_eq!(cost_label(0, 10, 0), "$0.000");
        assert_eq!(cost_label(0, 0, 10), "$0.000");
        assert_eq!(share_label(0.2), "<1%");
        assert_eq!(share_label(0.), "0%");
        let day = Date::new(2026, 5, 1).unwrap();
        assert_eq!(month_short(day, Language::Chinese), "5月");
        assert_eq!(month_short(day, Language::English), "May");
    }

    fn sample_dataset() -> AnalyticsDataset {
        let d1 = Date::new(2026, 12, 20).unwrap();
        let d2 = Date::new(2026, 12, 23).unwrap();
        let t1 = d1
            .at(10, 0, 0, 0)
            .to_zoned(TimeZone::system())
            .unwrap()
            .timestamp()
            .as_millisecond();
        let t2 = d2
            .at(15, 0, 0, 0)
            .to_zoned(TimeZone::system())
            .unwrap()
            .timestamp()
            .as_millisecond();
        AnalyticsDataset {
            events: vec![
                UsageEvent {
                    timestamp_ms: t2,
                    source: SourceId::Claude,
                    entry_id: 2,
                    native_id: "s2".into(),
                    session_title: "重构费用统计".into(),
                    project_path: None,
                    project_key: "Other-Project".into(),
                    model: "claude-opus-4-6".into(),
                    tokens: [1000, 500, 3000, 200],
                    usage_complete: true,
                    timing: None,
                },
                UsageEvent {
                    timestamp_ms: t1,
                    source: SourceId::Codex,
                    entry_id: 1,
                    native_id: "s1".into(),
                    session_title: "修复统计".into(),
                    project_path: None,
                    project_key: "CLI-Manager".into(),
                    model: "unknown-custom-model".into(),
                    tokens: [200, 100, 0, 0],
                    usage_complete: true,
                    timing: None,
                },
            ],
            sessions: vec![
                SessionFact {
                    entry_id: 1,
                    source: SourceId::Codex,
                    native_id: "s1".into(),
                    title: "修复统计".into(),
                    project_path: None,
                    project_key: "CLI-Manager".into(),
                    updated_ms: t1,
                    message_count: 4,
                    has_measured_usage: true,
                    total_tokens: 300,
                },
                SessionFact {
                    entry_id: 2,
                    source: SourceId::Claude,
                    native_id: "s2".into(),
                    title: "重构费用统计".into(),
                    project_path: None,
                    project_key: "Other-Project".into(),
                    updated_ms: t2,
                    message_count: 8,
                    has_measured_usage: true,
                    total_tokens: 4700,
                },
                SessionFact {
                    entry_id: 3,
                    source: SourceId::Adapter(super::super::super::adapters::Kind::Cursor),
                    native_id: "s3".into(),
                    title: "无用量会话".into(),
                    project_path: None,
                    project_key: "CLI-Manager".into(),
                    updated_ms: t2,
                    message_count: 5,
                    has_measured_usage: false,
                    total_tokens: 0,
                },
            ],
            model_totals: BTreeMap::new(),
            scanned_at: jiff::Zoned::now(),
            partial: false,
            skipped: 0,
        }
    }

    fn date(y: i16, m: i8, d: i8) -> Date {
        Date::new(y, m, d).unwrap()
    }

    fn local_ms(d: Date, hour: i8) -> i64 {
        let at = d.at(hour, 0, 0, 0).to_zoned(TimeZone::system()).unwrap();
        at.timestamp().as_millisecond()
    }

    fn bounds(start: Date, end: Date) -> DateBounds {
        let (start_ms, end_ms) = date_bounds_ms(start, end).unwrap();
        DateBounds {
            start_ms,
            end_ms,
            start_date: start,
            end_date: end,
        }
    }

    fn filter(start: Date, end: Date) -> OverviewFilter {
        OverviewFilter {
            source: None,
            project_path: None,
            project_key: None,
            model_query: String::new(),
            model_exact: false,
            bounds: bounds(start, end),
            previous: None,
            selected: None,
            metric: None,
        }
    }

    fn overview(ds: &AnalyticsDataset, filter: &OverviewFilter) -> OverviewSnapshot {
        build_overview(ds, filter, &Pricing::default(), Language::Chinese)
    }

    fn event(day: Date, hour: i8, entry_id: u64, tokens: u64) -> UsageEvent {
        UsageEvent {
            timestamp_ms: local_ms(day, hour),
            entry_id,
            tokens: [tokens, 0, 0, 0],
            ..sample_dataset().events.swap_remove(0)
        }
    }

    #[test]
    fn overview_and_request_logs_aggregate_consistently() {
        let ds = sample_dataset();
        let pricing = Pricing::default();
        let (start, end) = (date(2026, 12, 19), date(2026, 12, 25));
        let (start_ms, end_ms) = date_bounds_ms(start, end).unwrap();
        let ov = overview(&ds, &filter(start, end));
        assert_eq!(ov.totals.total_tokens(), 5000);
        assert_eq!(ov.totals.sessions, 3);
        assert_eq!(ov.unmeasured_sessions, 1);
        assert_eq!(ov.total_messages, 17);
        assert_eq!(ov.unpriced_models.len(), 2);
        assert_eq!(ov.peak_hour, Some(15));
        assert!(ov.totals.value(Metric::CacheHit).unwrap() > 60.);
        // 全部未定价时没有费用可看，自动改看 Token。
        assert_eq!((ov.metric, ov.rank_by), (Metric::Tokens, Metric::Tokens));
        assert_eq!((ov.unit, ov.trend.len()), (TrendUnit::Day, 7));
        assert!(ov.calendar.is_empty());
        assert_eq!(ov.trend[1].totals.sessions, 1);
        assert_eq!(ov.trend[4].totals.sessions, 2);
        assert_eq!(ov.trend[4].totals.value(Metric::Tokens), Some(4700.));
        assert_eq!(ov.trend[0].totals.value(Metric::CacheHit), None);
        assert_eq!(ov.models[0].item, "claude-opus-4-6");
        assert!((ov.models[0].share - 0.94).abs() < 1e-9);
        assert!(ov.models[0].cost_e14.is_none());
        // 没有用量的会话不进 Token 排行，但保留在会话明细里。
        assert_eq!(ov.sources.len(), 2);
        assert_eq!(ov.sessions.len(), 3);
        assert_eq!(ov.sessions[0].entry_id, 2);
        assert_eq!(ov.sessions[2].tokens, 0);

        let logs = build_request_logs(
            &ds,
            &RequestLogFilter {
                source: Some(SourceId::Claude),
                project_query: String::new(),
                project_path: None,
                model_query: String::new(),
                session_query: String::new(),
                start_ms,
                end_ms,
                page: 0,
            },
            &pricing,
        );
        assert_eq!(logs.total_records, 1);
        assert_eq!(logs.total_tokens, 4700);
        assert_eq!(logs.rows[0].event.native_id, "s2");
    }

    #[test]
    fn date_validation_and_heat_level() {
        let mut tw = TimeWindow {
            mode: WindowMode::Custom,
            custom_start: "2026-12-25".into(),
            custom_end: "2026-12-19".into(),
            ..Default::default()
        };
        assert!(tw.bounds(Language::Chinese).is_err());
        tw.custom_end = "2026-12-26".into();
        assert!(tw.bounds(Language::Chinese).is_ok());

        for (value, label) in [
            (9_999, "9,999"),
            (11_700, "11.7K"),
            (99_960, "100K"),
            (281_400, "281K"),
            (999_600, "1.0M"),
        ] {
            assert_eq!(table_count(value), label);
        }

        assert_eq!(calc_heat_level(0., 100.), 0);
        assert_eq!(calc_heat_level(10., 100.), 1);
        assert_eq!(calc_heat_level(35., 100.), 2);
        assert_eq!(calc_heat_level(60., 100.), 3);
        assert_eq!(calc_heat_level(90., 100.), 4);
    }
    #[test]
    fn selected_span_only_narrows_the_details() {
        let ds = sample_dataset();
        let mut f = filter(date(2026, 12, 19), date(2026, 12, 25));
        let whole = overview(&ds, &f);
        f.selected = Some(whole.trend[1].span);
        f.metric = Some(Metric::Sessions);
        let ov = overview(&ds, &f);
        assert_eq!(ov.totals.total_tokens(), 5000);
        assert_eq!(ov.trend[4].totals.total_tokens(), 4700);
        assert_eq!(ov.selected_title, "12/20 周日");
        assert_eq!(ov.parts, [200, 100, 0, 0]);
        assert_eq!((ov.projects.len(), ov.models.len()), (1, 1));
        assert_eq!(ov.sessions.len(), 1);
        assert_eq!(ov.peak_hour, Some(10));

        // 不在当前图上的时段视为没有选中。
        f.selected = Some((1, 2));
        let ov = overview(&ds, &f);
        assert!(ov.selected.is_none());
        assert_eq!(ov.sessions.len(), 3);
        // 按会话数排行时，没有用量的会话也算数。
        assert_eq!(ov.projects[0].item.key, "CLI-Manager");
        assert_eq!(ov.projects[0].sessions, 2);
        assert_eq!(ov.sources.len(), 3);
    }

    #[test]
    fn picked_models_match_exactly_and_typed_ones_partially() {
        let mut ds = sample_dataset();
        ds.events[0].model = "gpt-5-codex".into();
        ds.events[1].model = "gpt-5".into();
        let mut f = filter(date(2026, 12, 19), date(2026, 12, 25));
        f.model_query = "GPT-5".into();
        assert_eq!(overview(&ds, &f).models.len(), 2);
        f.model_exact = true;
        let ov = overview(&ds, &f);
        assert_eq!(ov.models.len(), 1);
        assert_eq!(ov.models[0].item, "gpt-5");
    }

    #[test]
    fn long_ranges_merge_periods_without_double_counting_sessions() {
        let units = |start: Date, end: Date| {
            let ov = overview(&AnalyticsDataset::default(), &filter(start, end));
            (ov.unit, ov.trend.len(), ov.calendar.len())
        };
        let end = date(2026, 12, 31);
        assert_eq!(units(end, end), (TrendUnit::Hour, 24, 0));
        assert_eq!(units(date(2026, 12, 1), end), (TrendUnit::Day, 31, 0));
        // 2026-10-01 是周四，首周只有四天，之后按周一对齐。
        assert_eq!(units(date(2026, 10, 1), end), (TrendUnit::Week, 14, 92));
        assert_eq!(units(date(2026, 1, 1), end), (TrendUnit::Month, 12, 365));
        assert_eq!(units(date(2025, 1, 15), end), (TrendUnit::Month, 24, 0));
        assert_eq!(units(date(2020, 1, 1), end), (TrendUnit::Year, 7, 0));

        let mut ds = sample_dataset();
        ds.events = vec![
            event(date(2026, 10, 5), 9, 2, 100),
            event(date(2026, 10, 11), 23, 2, 200),
            event(date(2026, 10, 12), 0, 2, 400),
        ];
        ds.sessions.clear();
        let ov = overview(&ds, &filter(date(2026, 10, 1), end));
        assert_eq!(ov.trend[0].title, "10/01–10/04");
        assert_eq!(ov.trend[1].title, "10/05–10/11");
        assert_eq!(ov.trend[1].totals.total_tokens(), 300);
        assert_eq!(ov.trend[1].totals.sessions, 1);
        assert_eq!(ov.trend[2].totals.total_tokens(), 400);
        assert_eq!(ov.totals.sessions, 1);
        assert_eq!(ov.calendar[4].totals.total_tokens(), 100);

        // 热力图选中的某一天同样有效。
        let mut f = filter(date(2026, 10, 1), end);
        f.selected = Some(ov.calendar[4].span);
        assert_eq!(overview(&ds, &f).parts[0], 100);
    }

    #[test]
    fn previous_period_covers_the_same_elapsed_time() {
        let at = |d: Date, h: i8, m: i8| d.at(h, m, 0, 0).to_zoned(TimeZone::system()).unwrap();
        let window = |mode| TimeWindow {
            mode,
            day: date(2026, 12, 26),
            month: (2026, 3),
            year: 2026,
            custom_start: "2026-12-01".into(),
            custom_end: "2026-12-10".into(),
        };
        let run = |mode, b: DateBounds, now: &jiff::Zoned| {
            window(mode).previous(&b, now).map(|p| {
                assert_eq!(p.start_ms, local_ms(p.start_date, 0));
                (p.start_date, p.end_date, p.partial, p.end_ms)
            })
        };
        let today = date(2026, 12, 26);
        let now = at(today, 14, 30);
        let half_past_two = |d| at(d, 14, 30).timestamp().as_millisecond();

        let day = run(WindowMode::Day, bounds(today, today), &now).unwrap();
        let yesterday = date(2026, 12, 25);
        assert_eq!(day, (yesterday, yesterday, true, half_past_two(yesterday)));

        let week = bounds(date(2026, 12, 20), today);
        let week = run(WindowMode::Week, week, &now).unwrap();
        let end = date(2026, 12, 19);
        assert_eq!(week, (date(2026, 12, 13), end, true, half_past_two(end)));

        // 已经结束的月份与完整的上一个月比较；二月较短也不越界。
        let march = || bounds(date(2026, 3, 1), date(2026, 3, 31));
        let month = run(WindowMode::Month, march(), &now).unwrap();
        assert_eq!(
            (month.0, month.1, month.2),
            (date(2026, 2, 1), date(2026, 2, 28), false)
        );
        let month = run(WindowMode::Month, march(), &at(date(2026, 3, 30), 9, 0)).unwrap();
        assert_eq!((month.1, month.2), (date(2026, 2, 28), false));

        let year = bounds(date(2026, 1, 1), date(2026, 12, 31));
        let year = run(WindowMode::Year, year, &now).unwrap();
        assert_eq!(
            (year.0, year.1, year.2),
            (date(2025, 1, 1), date(2025, 12, 26), true)
        );

        let custom = bounds(date(2026, 12, 1), date(2026, 12, 10));
        let custom = run(WindowMode::Custom, custom, &now).unwrap();
        assert_eq!(
            (custom.0, custom.1, custom.2),
            (date(2026, 11, 21), date(2026, 11, 30), false)
        );

        // 还没开始的时间段没有可比对象。
        let future = date(2027, 1, 1);
        assert!(run(WindowMode::Day, bounds(future, future), &now).is_none());
    }

    #[test]
    fn comparison_needs_complete_earlier_logs() {
        let mut ds = sample_dataset();
        ds.sessions.clear();
        ds.events = vec![
            event(date(2026, 12, 14), 9, 7, 100),
            event(date(2026, 12, 21), 9, 8, 150),
        ];
        let mut f = filter(date(2026, 12, 20), date(2026, 12, 26));
        let earlier = bounds(date(2026, 12, 13), date(2026, 12, 19));
        f.previous = Some(Previous {
            start_ms: earlier.start_ms,
            end_ms: earlier.end_ms,
            start_date: earlier.start_date,
            end_date: earlier.end_date,
            partial: false,
        });
        // 最早的日志晚于上期起点，说明更早的已被清理，不给出虚高的增幅。
        assert!(overview(&ds, &f).previous.is_none());

        ds.events.push(event(date(2026, 12, 1), 9, 9, 1));
        let before = overview(&ds, &f).previous.unwrap();
        assert_eq!((before.total_tokens(), before.sessions), (100, 1));
    }

    #[test]
    fn changes_read_naturally() {
        let zh = |m, now, before| change_label(m, now, before, Language::Chinese);
        assert_eq!(zh(Metric::Cost, 123., 100.).unwrap(), "↑ 23%");
        assert_eq!(zh(Metric::Tokens, 40., 100.).unwrap(), "↓ 60%");
        assert_eq!(zh(Metric::Sessions, 10., 10.).unwrap(), "持平");
        assert_eq!(zh(Metric::Cost, 1200., 100.).unwrap(), "↑ 12 倍");
        assert_eq!(zh(Metric::Cost, 5., 0.), None);
        assert_eq!(zh(Metric::CacheHit, 91.2, 90.).unwrap(), "↑ 1.2 百分点");
        assert_eq!(zh(Metric::CacheHit, 0., 90.).unwrap(), "↓ 90.0 百分点");
        assert_eq!(
            change_label(Metric::Cost, 1200., 100., Language::English).unwrap(),
            "↑ 12×"
        );
    }
}
