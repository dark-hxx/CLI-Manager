//! 远程标签的「今日项目用量」：由被控端统计它自己的会话记录，本机只按价格表估算费用。
use super::status_bar::{ProjectUsage, compact_tokens};
use crate::{
    plugins::remote_bridge::{ErrorCode, RpcError},
    pricing::Pricing,
    remote::{RemoteHost, RemoteHostState, link, place::Place},
    workspace::Workspace,
};
use gpui::{Context, Window};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const FEATURE: &str = "usage.v1";
const INTERVAL: Duration = Duration::from_secs(60);
/// 首次统计要读完今天的全部日志。
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MODELS: usize = 512;
const MAX_COUNT: u64 = 100_000_000_000_000_000;

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Counts {
    sessions: usize,
    rows: BTreeMap<String, [u64; 4]>,
    /// 各工具的合计，编号同 `Tool`；旧版对端没有。
    #[serde(default)]
    tools: Option<BTreeMap<String, u64>>,
    #[serde(default)]
    partial: bool,
}

impl Counts {
    /// 内容来自对端，超出合理范围的整份不用。
    fn valid(&self) -> bool {
        self.rows.len() <= MAX_MODELS
            && self.rows.iter().all(|(name, counts)| {
                (name.is_empty() || crate::provider::model_name(name))
                    && counts.iter().all(|&n| n <= MAX_COUNT)
            })
            && self
                .tools
                .iter()
                .flatten()
                .all(|(name, &n)| name.len() <= 32 && n <= MAX_COUNT)
    }
}

struct Entry {
    checked: Instant,
    counts: Option<Counts>,
    /// 最近一次读取失败的原因，`counts` 此时是之前的结果。
    error: Option<RpcError>,
}

impl Entry {
    fn refreshed(previous: Option<Self>, result: Result<Counts, RpcError>) -> Self {
        let checked = Instant::now();
        match result {
            Ok(counts) => Self {
                checked,
                counts: Some(counts),
                error: None,
            },
            Err(error) => Self {
                checked,
                counts: previous.and_then(|last| last.counts),
                error: Some(error),
            },
        }
    }
}

#[derive(Default)]
pub(super) struct RemoteUsage {
    /// 其中的数字属于哪一天，换日后全部作废。
    day: Option<jiff::civil::Date>,
    entries: HashMap<Place, Entry>,
    /// 前台正在显示、可以读取的项目。
    target: Option<Place>,
    /// 正在进行的读取；离开该项目时停止。
    running: Option<Arc<AtomicBool>>,
    refresh: Option<async_channel::Sender<()>>,
}

impl RemoteUsage {
    /// 切换项目、重新连上时立即读取，并停掉不再需要的读取。
    fn aim(&mut self, target: Option<Place>) {
        if self.target == target {
            return;
        }
        if let Some(running) = self.running.take() {
            running.store(true, Ordering::Relaxed);
        }
        if let Some(place) = &target
            && let Some(entry) = self.entries.get_mut(place)
            && entry.error.is_some()
            && let Some(due) = Instant::now().checked_sub(INTERVAL)
        {
            entry.checked = due;
        }
        self.target = target;
        if let Some(refresh) = &self.refresh {
            let _ = refresh.try_send(());
        }
    }

    fn due(&mut self, day: jiff::civil::Date) -> Option<Place> {
        if self.day != Some(day) {
            self.day = Some(day);
            self.entries.clear();
        }
        let place = self.target.as_ref()?;
        self.entries
            .get(place)
            .is_none_or(|entry| entry.checked.elapsed() >= INTERVAL)
            .then(|| place.clone())
    }
}

/// 不必发起调用就知道读不到的原因。
fn gate(host: Option<&RemoteHost>, shared: bool) -> Option<ErrorCode> {
    match host {
        Some(host) if host.state == RemoteHostState::Online => {
            if !host.supports(FEATURE) {
                Some(ErrorCode::Unsupported)
            } else {
                (!shared).then_some(ErrorCode::PathForbidden)
            }
        }
        _ => Some(ErrorCode::HostOffline),
    }
}

/// 「今日」按本机时区算，与本机项目的统计一致。
fn fetch(place: &Place, now: &jiff::Zoned, stop: &AtomicBool) -> Result<Counts, RpcError> {
    let failed = |err: String| RpcError::new(ErrorCode::Internal, err);
    let start = now.start_of_day().map_err(|e| failed(e.to_string()))?;
    let end = now
        .tomorrow()
        .and_then(|day| day.start_of_day())
        .map_err(|e| failed(e.to_string()))?;
    let params = json!({
        "startMs": start.timestamp().as_millisecond(),
        "endMs": end.timestamp().as_millisecond(),
    });
    let reply = place.call_until("usage.today", params, &[], TIMEOUT, stop)?;
    serde_json::from_value(reply.result)
        .ok()
        .filter(Counts::valid)
        .ok_or_else(|| failed("invalid usage".into()))
}

impl Workspace {
    fn remote_usage_gate(&self, place: &Place) -> Option<ErrorCode> {
        gate(
            self.remote.find_host(&place.plugin_id, &place.host_id),
            self.remote
                .find_project(&place.plugin_id, &place.host_id, &place.project_id)
                .is_some(),
        )
    }

    /// 每次绘制时调用，只在统计卡片或信息栏看得见用量时才读对方。
    pub(super) fn wake_remote_usage(&mut self) {
        let shown = self.wants_daily();
        let target = shown
            .then(|| self.remote_tab_place())
            .flatten()
            .filter(|place| self.remote_usage_gate(place).is_none());
        self.preferences.remote_usage.aim(target);
    }

    pub(crate) fn start_remote_usage(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.preferences.remote_usage.refresh = Some(sender);
        cx.spawn_in(window, async move |view, cx| {
            loop {
                let now = jiff::Zoned::now();
                let day = now.date();
                let Ok(job) = view.update_in(cx, |ui, window, _| {
                    if !window.is_visible() || !window.is_window_active() {
                        return None;
                    }
                    let state = &mut ui.preferences.remote_usage;
                    let place = state.due(day)?;
                    let stop = Arc::new(AtomicBool::new(false));
                    state.running = Some(stop.clone());
                    Some((place, stop))
                }) else {
                    break;
                };
                if let Some((place, stop)) = job {
                    let (place, stop, result) = cx
                        .background_executor()
                        .spawn(async move {
                            let result = fetch(&place, &now, &stop);
                            (place, stop, result)
                        })
                        .await;
                    let saved = view.update(cx, |ui, cx| {
                        let state = &mut ui.preferences.remote_usage;
                        if stop.load(Ordering::Relaxed) || state.day != Some(day) {
                            return;
                        }
                        state.running = None;
                        let entry = Entry::refreshed(state.entries.remove(&place), result);
                        state.entries.insert(place, entry);
                        cx.notify();
                    });
                    if saved.is_err() {
                        break;
                    }
                }
                Self::wait_for_sample(
                    cx.background_executor().timer(Duration::from_secs(2)),
                    &refresh,
                )
                .await;
            }
        })
        .detach();
    }

    /// 前台是远程标签时，返回它的今日用量和要提示的说明；本机标签返回 `None`。
    pub(super) fn remote_project_usage(&self) -> Option<(Option<ProjectUsage>, Option<String>)> {
        let place = self.remote_tab_place()?;
        let entry = self.preferences.remote_usage.entries.get(&place);
        let error = self
            .remote_usage_gate(&place)
            .map(|code| RpcError::new(code, ""))
            .or_else(|| entry?.error.clone())
            .map(|err| link::explain(&err, self.prefs.lang));
        let counts = entry.and_then(|entry| entry.counts.as_ref());
        let usage = counts.and_then(|c| self.usage_totals(c.sessions, &c.rows, c.partial));
        let note = match (error, counts) {
            (Some(why), _) if usage.is_some() => Some(format!(
                "{why}{}",
                self.t("（显示上次结果）", " (showing the previous result)")
            )),
            (Some(why), _) => Some(why),
            (None, None) => Some(
                self.t("正在读取远程项目的今日用量…", "Reading today's usage…")
                    .into(),
            ),
            (None, Some(_)) if usage.is_none() => Some(
                self.t(
                    "对方电脑上暂无该项目的今日记录",
                    "No usage for this project today on the remote computer",
                )
                .into(),
            ),
            (None, Some(_)) => None,
        };
        Some((usage, note))
    }

    /// 信息栏的今日用量（15..=18）：前台是远程标签时，返回对方项目的数值与说明。
    pub(super) fn remote_daily_metric(&self, id: usize) -> Option<(String, String)> {
        let place = self.remote_tab_place()?;
        let (usage, note) = self.remote_project_usage()?;
        let label = self.labels()[id];
        let counts = self
            .preferences
            .remote_usage
            .entries
            .get(&place)
            .and_then(|entry| entry.counts.as_ref());
        let tool = match id {
            17 => Some("claude"),
            18 => Some("codex"),
            _ => None,
        };
        let total = |tools: &BTreeMap<String, u64>, key| tools.get(key).copied().unwrap_or(0);
        let amount = match (tool, counts) {
            (_, None) => None,
            (Some(key), Some(counts)) => match &counts.tools {
                Some(tools) => Some(total(tools, key)),
                None => {
                    let why = self.t(
                        "对方版本不支持按工具统计",
                        "The remote version cannot split usage by tool",
                    );
                    return Some(("—".into(), format!("{label}\n{why}")));
                }
            },
            (None, Some(counts)) => Some(
                counts
                    .rows
                    .values()
                    .flatten()
                    .fold(0u64, |sum, &n| sum.saturating_add(n)),
            ),
        };
        let partial = if usage.as_ref().is_some_and(|u| u.partial) {
            self.t("（部分统计）", " (partial)")
        } else {
            ""
        };
        let scope = self.t(
            "对方电脑上的当前项目，按本机日期统计，含缓存",
            "This project on the remote computer, today in local time, including cached tokens",
        );
        let (value, full) = match amount {
            None => ("—".into(), "—".into()),
            Some(_) if id == 16 => {
                let cost = usage.map_or_else(|| Pricing::format_usd_e14(0), |usage| usage.cost);
                (cost.clone(), cost)
            }
            Some(n) => (compact_tokens(n), n.to_string()),
        };
        let mut tip = format!("{label} · {full}{partial}\n{scope}");
        if let Some(note) = note {
            tip.push('\n');
            tip.push_str(&note);
        }
        Some((value, tip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::link::{Reply, fake};
    use serde_json::Value;

    fn place(plugin_id: &str) -> Place {
        Place {
            plugin_id: plugin_id.into(),
            host_id: "h".into(),
            project_id: "p".into(),
            rel: String::new(),
        }
    }

    fn counts(n: u64) -> Counts {
        Counts {
            sessions: 1,
            rows: BTreeMap::from([("m".into(), [n; 4])]),
            tools: None,
            partial: false,
        }
    }

    fn answer(result: Value) -> Result<Counts, RpcError> {
        let id = fake(move |method, params, _| {
            assert_eq!(method, "usage.today");
            assert_eq!(params["remoteProjectId"], "p");
            let day = params["endMs"].as_i64().unwrap() - params["startMs"].as_i64().unwrap();
            assert_eq!(day, 24 * 3_600_000);
            Ok(Reply {
                result: result.clone(),
                body: Vec::new(),
            })
        });
        let now = "2027-01-01T08:00:00[UTC]".parse().unwrap();
        fetch(&place(&id), &now, &AtomicBool::new(false))
    }

    #[test]
    fn remote_counts_are_checked_before_use() {
        let good = answer(json!({ "sessions": 1, "rows": { "m": [5, 5, 5, 5] } }));
        assert_eq!(good.unwrap(), counts(5));
        for rows in [
            json!({ "bad\nname": [1, 1, 1, 1] }),
            json!({ "m": [u64::MAX, 1, 1, 1] }),
            json!({ "m": [1, 1] }),
        ] {
            assert!(answer(json!({ "sessions": 1, "rows": rows })).is_err());
        }
        assert!(answer(json!({})).is_err());
        let split = json!({ "sessions": 1, "rows": {}, "tools": { "claude": 7 } });
        let tools = answer(split).unwrap().tools.unwrap();
        assert_eq!(tools.get("claude"), Some(&7));
        let huge = json!({ "sessions": 1, "rows": {}, "tools": { "claude": u64::MAX } });
        assert!(answer(huge).is_err());
    }

    #[test]
    fn unavailable_projects_are_not_called() {
        let host = |state: &str, features: &[&str]| -> RemoteHost {
            serde_json::from_value(json!({
                "hostId": "h", "label": "B", "endpointHint": "", "state": state,
                "os": "windows", "arch": "x64", "fingerprintShort": "", "features": features,
            }))
            .unwrap()
        };
        let online = host("online", &[FEATURE]);
        assert!(gate(Some(&online), true).is_none());
        let code = |host: Option<&RemoteHost>, shared| gate(host, shared).unwrap() as i32;
        assert_eq!(code(Some(&online), false), ErrorCode::PathForbidden as i32);
        let old = host("online", &["git.v1"]);
        assert_eq!(code(Some(&old), true), ErrorCode::Unsupported as i32);
        let offline = host("offline", &[FEATURE]);
        assert_eq!(code(Some(&offline), true), ErrorCode::HostOffline as i32);
        assert_eq!(code(None, true), ErrorCode::HostOffline as i32);
    }

    #[test]
    fn a_failed_read_keeps_the_previous_numbers() {
        let first = Entry::refreshed(None, Ok(counts(3)));
        let offline = || RpcError::new(ErrorCode::HostOffline, "");
        let kept = Entry::refreshed(Some(first), Err(offline()));
        assert_eq!(kept.counts, Some(counts(3)));
        assert!(kept.error.is_some());
        let next = Entry::refreshed(Some(kept), Ok(counts(4)));
        assert_eq!((next.counts, next.error), (Some(counts(4)), None));
        assert!(Entry::refreshed(None, Err(offline())).counts.is_none());
    }

    #[test]
    fn reads_follow_the_visible_project_and_the_date() {
        let day = jiff::civil::date(2027, 1, 1);
        let mut state = RemoteUsage::default();
        assert_eq!(state.due(day), None);
        let (a, b) = (place("a"), place("b"));
        state.aim(Some(a.clone()));
        assert_eq!(state.due(day), Some(a.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        state.running = Some(stop.clone());
        state.aim(Some(a.clone()));
        assert!(!stop.load(Ordering::Relaxed), "still wanted");
        state
            .entries
            .insert(a.clone(), Entry::refreshed(None, Ok(counts(1))));
        assert_eq!(state.due(day), None, "just read");

        state.aim(Some(b.clone()));
        assert!(stop.load(Ordering::Relaxed));
        assert_eq!(state.due(day), Some(b.clone()));
        state.aim(Some(a.clone()));
        assert_eq!(state.due(day), None, "numbers are kept while switching");
        assert_eq!(state.due(day.tomorrow().unwrap()), Some(a));
        assert!(state.entries.is_empty(), "yesterday's numbers are dropped");
    }
}
