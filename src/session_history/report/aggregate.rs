//! 纯内存统计聚合、时间窗口、热力图分档、异常标记与请求日志分页查询。
use super::extract::{AnalyticsDataset, SourceId, UsageEvent};
use crate::{model::Language, pricing::Pricing, session_history::reader};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Granularity {
    Hour,
    Day,
}

#[derive(Clone, Debug)]
pub(super) struct DateBounds {
    pub start_ms: i64,
    pub end_ms: i64,
    pub start_date: Date,
    pub end_date: Date,
    pub granularity: Granularity,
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
        let (start, end, granularity) = match self.mode {
            WindowMode::Day => (self.day, self.day, Granularity::Hour),
            WindowMode::Week => {
                let today = jiff::Zoned::now().date();
                let start = today
                    .checked_sub(jiff::Span::new().days(6))
                    .unwrap_or(today);
                (start, today, Granularity::Day)
            }
            WindowMode::Month => {
                let start = Date::new(self.month.0, self.month.1, 1)
                    .map_err(|_| lang.t("月份无效", "Invalid month"))?;
                let end = start
                    .checked_add(jiff::Span::new().days(start.days_in_month() as i64 - 1))
                    .map_err(|_| lang.t("月份无效", "Invalid month"))?;
                (start, end, Granularity::Day)
            }
            WindowMode::Year => {
                let start =
                    Date::new(self.year, 1, 1).map_err(|_| lang.t("年份无效", "Invalid year"))?;
                let end =
                    Date::new(self.year, 12, 31).map_err(|_| lang.t("年份无效", "Invalid year"))?;
                (start, end, Granularity::Day)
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
                (
                    s,
                    e,
                    if s == e {
                        Granularity::Hour
                    } else {
                        Granularity::Day
                    },
                )
            }
        };
        let (start_ms, end_ms) = date_bounds_ms(start, end)
            .ok_or_else(|| lang.t("日期范围超出限制", "Date out of range"))?;
        Ok(DateBounds {
            start_ms,
            end_ms,
            start_date: start,
            end_date: end,
            granularity,
        })
    }

    pub(super) fn range_label(&self, bounds: &DateBounds, lang: Language) -> String {
        match self.mode {
            WindowMode::Day => format!("{}", bounds.start_date),
            WindowMode::Week => format!(
                "{} {}–{}",
                lang.t("近 7 天 ·", "7d ·"),
                short_md(bounds.start_date),
                short_md(bounds.end_date)
            ),
            WindowMode::Month => format!("{}-{:02}", self.month.0, self.month.1),
            WindowMode::Year => format!("{}", self.year),
            WindowMode::Custom => format!(
                "{} {} {}",
                bounds.start_date,
                lang.t("至", "to"),
                bounds.end_date
            ),
        }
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

fn month_short(date: Date, lang: Language) -> String {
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

pub(super) fn calc_heat_level(value: u64, max: u64) -> u8 {
    if value == 0 || max == 0 {
        return 0;
    }
    let ratio = value as f64 / max as f64;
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
    pub bounds: DateBounds,
}

#[derive(Clone, Debug)]
pub(super) struct TrendBucket {
    pub start_ms: i64,
    pub axis_label: String,
    pub title: String,
    pub tokens: [u64; 4],
    pub total_tokens: u64,
    pub cost_e14: u128,
    pub sessions: usize,
    pub messages: usize,
}

#[derive(Clone, Debug)]
pub(super) struct ProjectRank {
    pub project_path: Option<PathBuf>,
    pub project_key: String,
    pub tokens: u64,
    pub cost_e14: u128,
    pub sessions: usize,
    pub ratio: f64,
}

#[derive(Clone, Debug)]
pub(super) struct ModelRank {
    pub model: String,
    pub total_tokens: u64,
    pub cost_e14: Option<u128>,
    pub ratio: f64,
}

#[derive(Clone, Debug)]
pub(super) struct SourceBreakdown {
    pub source: SourceId,
    pub tokens: [u64; 4],
    pub total_tokens: u64,
    pub cost_e14: u128,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HourBucket {
    pub messages: usize,
    pub tokens: u64,
    pub sessions: usize,
}

#[derive(Clone, Debug)]
pub(super) struct HeatmapCell {
    pub start_ms: i64,
    pub label: String,
    pub title: String,
    pub weekday_idx: usize,
    pub month_label: Option<String>,
    pub sessions: usize,
    pub messages: usize,
    pub tokens: u64,
    pub level: u8,
    pub session_ids: Vec<u64>,
}

#[derive(Clone, Debug)]
pub(super) struct DrilldownSession {
    pub entry_id: u64,
    pub source: SourceId,
    pub title: String,
    pub project_key: String,
    pub messages: usize,
    pub tokens: u64,
    pub cost_e14: Option<u128>,
}

#[derive(Clone, Debug)]
pub(super) struct OverviewSnapshot {
    pub granularity: Granularity,
    pub total_tokens: u64,
    pub tokens_by_part: [u64; 4],
    pub total_cost_e14: u128,
    pub unpriced_tokens: u64,
    pub unpriced_models: Vec<String>,
    pub priced_coverage_pct: f64,
    pub total_sessions: usize,
    #[cfg(test)]
    pub measured_sessions: usize,
    pub unmeasured_sessions: usize,
    pub total_messages: usize,
    pub tokens_per_session: u64,
    pub avg_daily_tokens: u64,
    pub cache_hit_pct: f64,
    pub trend: Vec<TrendBucket>,
    pub peak_index: Option<usize>,
    pub projects: Vec<ProjectRank>,
    pub models: Vec<ModelRank>,
    pub sources: Vec<SourceBreakdown>,
    pub hourly: [HourBucket; 24],
    pub peak_hour: Option<usize>,
    pub heatmap: Vec<HeatmapCell>,
    pub selected_bucket: Option<i64>,
    pub selected_bucket_title: String,
    pub drilldown_sessions: Vec<DrilldownSession>,
    pub only_unmeasured: bool,
}

fn match_project(
    path: Option<&PathBuf>,
    key: &str,
    filter_path: Option<&PathBuf>,
    filter_key: Option<&str>,
) -> bool {
    if let Some(target) = filter_path {
        return path.is_some_and(|p| reader::same_directory(p, target));
    }
    if let Some(target) = filter_key {
        return key == target;
    }
    true
}

fn bucket_start_ms(ms: i64, granularity: Granularity, tz: &TimeZone) -> (i64, Date, i8) {
    let ts = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
    let z = ts.to_zoned(tz.clone());
    let d = z.date();
    let h = z.hour();
    let start = match granularity {
        Granularity::Hour => d.at(h, 0, 0, 0),
        Granularity::Day => d.at(0, 0, 0, 0),
    }
    .to_zoned(tz.clone())
    .map(|v| v.timestamp().as_millisecond())
    .unwrap_or(ms);
    (start, d, h)
}

pub(super) fn build_overview(
    dataset: &AnalyticsDataset,
    filter: &OverviewFilter,
    pricing: &Pricing,
    selected_bucket: Option<i64>,
    lang: Language,
) -> OverviewSnapshot {
    let tz = TimeZone::system();
    let mq = filter.model_query.trim().to_ascii_lowercase();
    let bounds = &filter.bounds;
    let mut bucket_map = BTreeMap::<i64, TrendBucket>::new();
    let mut bucket_sessions = HashMap::<i64, HashSet<u64>>::new();
    let mut bucket_msgs = HashMap::<i64, usize>::new();

    // 预先补齐时间轴分桶，确保空天/空小时也连续绘制。
    match bounds.granularity {
        Granularity::Hour => {
            for h in 0..24i8 {
                if let Ok(z) = bounds.start_date.at(h, 0, 0, 0).to_zoned(tz.clone()) {
                    let ms = z.timestamp().as_millisecond();
                    bucket_map.insert(
                        ms,
                        TrendBucket {
                            start_ms: ms,
                            axis_label: format!("{h:02}"),
                            title: format!("{h:02}:00"),
                            tokens: [0; 4],
                            total_tokens: 0,
                            cost_e14: 0,
                            sessions: 0,
                            messages: 0,
                        },
                    );
                }
            }
        }
        Granularity::Day => {
            let mut cursor = bounds.start_date;
            let mut count = 0usize;
            while cursor <= bounds.end_date && count < 400 {
                if let Ok(z) = cursor.at(0, 0, 0, 0).to_zoned(tz.clone()) {
                    let ms = z.timestamp().as_millisecond();
                    bucket_map.insert(
                        ms,
                        TrendBucket {
                            start_ms: ms,
                            axis_label: short_md(cursor),
                            title: format!("{} {}", short_md(cursor), weekday_short(cursor, lang)),
                            tokens: [0; 4],
                            total_tokens: 0,
                            cost_e14: 0,
                            sessions: 0,
                            messages: 0,
                        },
                    );
                }
                let Ok(next) = cursor.checked_add(jiff::Span::new().days(1)) else {
                    break;
                };
                cursor = next;
                count += 1;
            }
        }
    }

    let mut tokens_by_part = [0u64; 4];
    let mut total_cost_e14 = 0u128;
    let mut unpriced_tokens = 0u64;
    let mut unpriced_set = BTreeMap::<String, ()>::new();
    let mut measured_session_ids = HashSet::<u64>::new();
    let mut proj_agg = HashMap::<String, (Option<PathBuf>, u64, u128, HashSet<u64>)>::new();
    let mut model_agg = BTreeMap::<String, [u64; 4]>::new();
    let mut src_agg = BTreeMap::<SourceId, ([u64; 4], u128)>::new();
    let mut hourly = [HourBucket::default(); 24];
    let mut hourly_sessions: [HashSet<u64>; 24] = std::array::from_fn(|_| HashSet::new());
    let mut session_tokens = HashMap::<u64, (u64, Option<u128>)>::new();
    let mut bucket_session_tokens = HashMap::<(i64, u64), (u64, u128, bool)>::new();

    for ev in &dataset.events {
        if ev.timestamp_ms < bounds.start_ms || ev.timestamp_ms > bounds.end_ms {
            continue;
        }
        if filter.source.is_some_and(|s| s != ev.source) {
            continue;
        }
        if !match_project(
            ev.project_path.as_ref(),
            &ev.project_key,
            filter.project_path.as_ref(),
            filter.project_key.as_deref(),
        ) {
            continue;
        }
        if !mq.is_empty() && !ev.model.to_ascii_lowercase().contains(&mq) {
            continue;
        }
        let sum = ev.total_tokens();
        let cost = pricing.model_cost_e14(&ev.model, ev.tokens);
        for (dst, n) in tokens_by_part.iter_mut().zip(ev.tokens) {
            *dst = dst.saturating_add(n);
        }
        if let Some(c) = cost {
            total_cost_e14 = total_cost_e14.saturating_add(c);
        } else {
            unpriced_tokens = unpriced_tokens.saturating_add(sum);
            if !ev.model.is_empty() {
                unpriced_set.insert(ev.model.clone(), ());
            }
        }
        measured_session_ids.insert(ev.entry_id);

        let (bms, _d, h) = bucket_start_ms(ev.timestamp_ms, bounds.granularity, &tz);
        if let Some(b) = bucket_map.get_mut(&bms) {
            for (dst, n) in b.tokens.iter_mut().zip(ev.tokens) {
                *dst = dst.saturating_add(n);
            }
            b.total_tokens = b.total_tokens.saturating_add(sum);
            if let Some(c) = cost {
                b.cost_e14 = b.cost_e14.saturating_add(c);
            }
        }
        bucket_sessions.entry(bms).or_default().insert(ev.entry_id);
        let h_idx = h.clamp(0, 23) as usize;
        hourly[h_idx].tokens = hourly[h_idx].tokens.saturating_add(sum);
        hourly_sessions[h_idx].insert(ev.entry_id);

        let p = proj_agg
            .entry(ev.project_key.clone())
            .or_insert_with(|| (ev.project_path.clone(), 0, 0, HashSet::new()));
        p.1 = p.1.saturating_add(sum);
        if let Some(c) = cost {
            p.2 = p.2.saturating_add(c);
        }
        p.3.insert(ev.entry_id);

        let m = model_agg.entry(ev.model.clone()).or_default();
        for (dst, n) in m.iter_mut().zip(ev.tokens) {
            *dst = dst.saturating_add(n);
        }

        let s = src_agg.entry(ev.source).or_insert(([0; 4], 0));
        for (dst, n) in s.0.iter_mut().zip(ev.tokens) {
            *dst = dst.saturating_add(n);
        }
        if let Some(c) = cost {
            s.1 = s.1.saturating_add(c);
        }

        let st = session_tokens.entry(ev.entry_id).or_insert((0, None));
        st.0 = st.0.saturating_add(sum);
        if let Some(c) = cost {
            st.1 = Some(st.1.unwrap_or(0).saturating_add(c));
        }

        let bst = bucket_session_tokens
            .entry((bms, ev.entry_id))
            .or_insert((0, 0, false));
        bst.0 = bst.0.saturating_add(sum);
        if let Some(c) = cost {
            bst.1 = bst.1.saturating_add(c);
            bst.2 = true;
        }
    }

    // 补充会话数与消息数（含无 usage 记录的会话）。
    let mut all_session_ids = HashSet::<u64>::new();
    let mut session_map = HashMap::<u64, &super::extract::SessionFact>::new();
    let mut total_messages = 0usize;
    for sess in &dataset.sessions {
        if sess.updated_ms < bounds.start_ms || sess.updated_ms > bounds.end_ms {
            continue;
        }
        if filter.source.is_some_and(|s| s != sess.source) {
            continue;
        }
        if !match_project(
            sess.project_path.as_ref(),
            &sess.project_key,
            filter.project_path.as_ref(),
            filter.project_key.as_deref(),
        ) {
            continue;
        }
        if !mq.is_empty() && !measured_session_ids.contains(&sess.entry_id) {
            continue;
        }
        session_map.insert(sess.entry_id, sess);
        if all_session_ids.insert(sess.entry_id) {
            total_messages = total_messages.saturating_add(sess.message_count);
            let (bms, _d, h) = bucket_start_ms(sess.updated_ms, bounds.granularity, &tz);
            bucket_sessions
                .entry(bms)
                .or_default()
                .insert(sess.entry_id);
            *bucket_msgs.entry(bms).or_default() += sess.message_count;
            let h_idx = h.clamp(0, 23) as usize;
            hourly[h_idx].messages = hourly[h_idx].messages.saturating_add(sess.message_count);
            hourly_sessions[h_idx].insert(sess.entry_id);
            if !sess.has_measured_usage {
                let p = proj_agg
                    .entry(sess.project_key.clone())
                    .or_insert_with(|| (sess.project_path.clone(), 0, 0, HashSet::new()));
                p.3.insert(sess.entry_id);
            }
        }
    }
    // 确保事件引用的会话也进入汇总集合。
    for sess in &dataset.sessions {
        if measured_session_ids.contains(&sess.entry_id) {
            session_map.insert(sess.entry_id, sess);
            if all_session_ids.insert(sess.entry_id) {
                total_messages = total_messages.saturating_add(sess.message_count);
            }
        }
    }

    for i in 0..24 {
        hourly[i].sessions = hourly_sessions[i].len();
    }
    let peak_hour = (0..24)
        .max_by_key(|&i| (hourly[i].messages, hourly[i].tokens))
        .filter(|&i| hourly[i].messages > 0 || hourly[i].tokens > 0);

    let mut trend = Vec::with_capacity(bucket_map.len());
    for (ms, mut b) in bucket_map {
        b.sessions = bucket_sessions.get(&ms).map_or(0, HashSet::len);
        b.messages = bucket_msgs.get(&ms).copied().unwrap_or(0);
        trend.push(b);
    }
    let peak_index = trend
        .iter()
        .enumerate()
        .max_by_key(|(_, b)| (b.total_tokens, b.cost_e14, b.sessions))
        .filter(|(_, b)| b.total_tokens > 0 || b.sessions > 0)
        .map(|(i, _)| i);

    let total_tokens = tokens_by_part
        .into_iter()
        .fold(0u64, |acc, n| acc.saturating_add(n));
    let total_sessions = all_session_ids.len();
    let measured_sessions = measured_session_ids.len();
    let unmeasured_sessions = total_sessions.saturating_sub(measured_sessions);
    let only_unmeasured =
        total_sessions > 0 && unmeasured_sessions == total_sessions && total_tokens == 0;
    let priced_tokens = total_tokens.saturating_sub(unpriced_tokens);
    let priced_coverage_pct = if total_tokens > 0 {
        priced_tokens as f64 / total_tokens as f64 * 100.0
    } else {
        0.0
    };
    let tokens_per_session = if measured_sessions > 0 {
        total_tokens / measured_sessions as u64
    } else {
        0
    };
    let day_span = bounds
        .start_date
        .until(bounds.end_date)
        .ok()
        .map(|s| s.get_days().max(0) as u64 + 1)
        .unwrap_or(1);
    let avg_daily_tokens = total_tokens / day_span;
    let cache_hit_pct = cache_hit_rate(tokens_by_part) * 100.0;

    let mut projects: Vec<ProjectRank> = proj_agg
        .into_iter()
        .map(|(key, (path, tokens, cost_e14, sids))| ProjectRank {
            project_path: path,
            project_key: key,
            tokens,
            cost_e14,
            sessions: sids.len(),
            ratio: 0.0,
        })
        .collect();
    projects.sort_unstable_by(|a, b| {
        if only_unmeasured {
            b.sessions.cmp(&a.sessions)
        } else {
            b.tokens
                .cmp(&a.tokens)
                .then_with(|| b.sessions.cmp(&a.sessions))
        }
    });
    let max_proj = projects
        .first()
        .map(|p| {
            if only_unmeasured {
                p.sessions as f64
            } else {
                p.tokens as f64
            }
        })
        .unwrap_or(0.0);
    for p in &mut projects {
        let v = if only_unmeasured {
            p.sessions as f64
        } else {
            p.tokens as f64
        };
        p.ratio = if max_proj > 0.0 { v / max_proj } else { 0.0 };
    }
    projects.truncate(8);

    let mut models: Vec<ModelRank> = model_agg
        .into_iter()
        .map(|(model, tokens)| {
            let total = tokens.into_iter().sum::<u64>();
            let cost_e14 = pricing.model_cost_e14(&model, tokens);
            ModelRank {
                model,
                total_tokens: total,
                cost_e14,
                ratio: 0.0,
            }
        })
        .filter(|m| m.total_tokens > 0)
        .collect();
    models.sort_unstable_by(|a, b| b.total_tokens.cmp(&a.total_tokens));
    let max_model = models.first().map(|m| m.total_tokens as f64).unwrap_or(0.0);
    for m in &mut models {
        m.ratio = if max_model > 0.0 {
            m.total_tokens as f64 / max_model
        } else {
            0.0
        };
    }

    let mut sources: Vec<SourceBreakdown> = src_agg
        .into_iter()
        .map(|(source, (tokens, cost_e14))| SourceBreakdown {
            source,
            tokens,
            total_tokens: tokens.into_iter().sum(),
            cost_e14,
        })
        .filter(|s| s.total_tokens > 0)
        .collect();
    sources.sort_unstable_by(|a, b| b.total_tokens.cmp(&a.total_tokens));

    // 热力图（按时间分桶）
    let max_heat = trend
        .iter()
        .map(|b| {
            if only_unmeasured {
                b.sessions as u64
            } else {
                b.total_tokens.max(b.sessions as u64)
            }
        })
        .max()
        .unwrap_or(0);
    let mut last_month: Option<i8> = None;
    let heatmap: Vec<HeatmapCell> = trend
        .iter()
        .map(|b| {
            let ts = Timestamp::from_millisecond(b.start_ms).unwrap_or(Timestamp::UNIX_EPOCH);
            let z = ts.to_zoned(tz.clone());
            let d = z.date();
            let month_label =
                if bounds.granularity == Granularity::Day && last_month != Some(d.month()) {
                    last_month = Some(d.month());
                    Some(month_short(d, lang))
                } else {
                    None
                };
            let metric = if only_unmeasured {
                b.sessions as u64
            } else if b.total_tokens > 0 {
                b.total_tokens
            } else {
                b.sessions as u64
            };
            let session_ids = bucket_sessions
                .get(&b.start_ms)
                .map(|set| set.iter().copied().collect::<Vec<_>>())
                .unwrap_or_default();
            HeatmapCell {
                start_ms: b.start_ms,
                label: b.axis_label.clone(),
                title: b.title.clone(),
                weekday_idx: d.weekday().to_monday_zero_offset() as usize,
                month_label,
                sessions: b.sessions,
                messages: b.messages,
                tokens: b.total_tokens,
                level: calc_heat_level(metric, max_heat),
                session_ids,
            }
        })
        .collect();

    let effective_selected = selected_bucket
        .filter(|ms| heatmap.iter().any(|c| c.start_ms == *ms))
        .or_else(|| peak_index.and_then(|i| heatmap.get(i).map(|c| c.start_ms)));

    let (selected_bucket_title, mut drilldown_sessions) =
        match effective_selected.and_then(|ms| heatmap.iter().find(|c| c.start_ms == ms)) {
            Some(cell) => {
                let mut list = Vec::new();
                for &sid in &cell.session_ids {
                    if let Some(sess) = session_map.get(&sid) {
                        let (tokens, cost_e14) = bucket_session_tokens
                            .get(&(cell.start_ms, sid))
                            .map(|&(t, c, has)| (t, has.then_some(c)))
                            .or_else(|| session_tokens.get(&sid).copied())
                            .unwrap_or((0, None));
                        list.push(DrilldownSession {
                            entry_id: sid,
                            source: sess.source,
                            title: sess.title.clone(),
                            project_key: sess.project_key.clone(),
                            messages: sess.message_count,
                            tokens,
                            cost_e14,
                        });
                    }
                }
                (cell.title.clone(), list)
            }
            None => (String::new(), Vec::new()),
        };
    drilldown_sessions.sort_unstable_by(|a, b| {
        b.tokens
            .cmp(&a.tokens)
            .then_with(|| b.messages.cmp(&a.messages))
    });

    OverviewSnapshot {
        granularity: bounds.granularity,
        total_tokens,
        tokens_by_part,
        total_cost_e14,
        unpriced_tokens,
        unpriced_models: unpriced_set.into_keys().collect(),
        priced_coverage_pct,
        total_sessions,
        #[cfg(test)]
        measured_sessions,
        unmeasured_sessions,
        total_messages,
        tokens_per_session,
        avg_daily_tokens,
        cache_hit_pct,
        trend,
        peak_index,
        projects,
        models,
        sources,
        hourly,
        peak_hour,
        heatmap,
        selected_bucket: effective_selected,
        selected_bucket_title,
        drilldown_sessions,
        only_unmeasured,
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
                    project_key: "CLI-Manager".into(),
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
                    project_key: "FarDock".into(),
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
                    project_key: "FarDock".into(),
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
                    project_key: "CLI-Manager".into(),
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
                    project_key: "FarDock".into(),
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

    #[test]
    fn overview_and_request_logs_aggregate_consistently() {
        let ds = sample_dataset();
        let pricing = Pricing::default();
        let start = Date::new(2026, 12, 19).unwrap();
        let end = Date::new(2026, 12, 25).unwrap();
        let (start_ms, end_ms) = date_bounds_ms(start, end).unwrap();
        let ov = build_overview(
            &ds,
            &OverviewFilter {
                source: None,
                project_path: None,
                project_key: None,
                model_query: String::new(),
                bounds: DateBounds {
                    start_ms,
                    end_ms,
                    start_date: start,
                    end_date: end,
                    granularity: Granularity::Day,
                },
            },
            &pricing,
            None,
            Language::Chinese,
        );
        assert_eq!(ov.total_tokens, 5000);
        assert_eq!(ov.total_sessions, 3);
        assert_eq!(ov.measured_sessions, 2);
        assert_eq!(ov.unmeasured_sessions, 1);
        assert_eq!(ov.total_messages, 17);
        assert_eq!(ov.unpriced_models.len(), 2);
        assert_eq!(ov.peak_hour, Some(15));
        assert!(ov.cache_hit_pct > 60.0);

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

        assert_eq!(calc_heat_level(0, 100), 0);
        assert_eq!(calc_heat_level(10, 100), 1);
        assert_eq!(calc_heat_level(35, 100), 2);
        assert_eq!(calc_heat_level(60, 100), 3);
        assert_eq!(calc_heat_level(90, 100), 4);
    }
}
