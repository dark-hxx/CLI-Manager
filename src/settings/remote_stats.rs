//! 信息栏在远程标签时显示的对方电脑状态：处理器、内存、网络、磁盘和项目分支。
use crate::{
    plugins::remote_bridge::{ErrorCode, RpcError},
    remote::{RemoteHost, RemoteHostState, link, place::Place},
    workspace::Workspace,
};
use gpui::{Context, Window};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// 信息栏条目编号，见 `labels`。
const BRANCH_ITEM: usize = 5;
const INFO_NETWORK_UP: usize = 11;

const FEATURE: &str = "system.v1";
const INTERVAL: Duration = Duration::from_secs(4);
/// 切换分支不频繁，且对方每次都要运行 git。
const BRANCH_INTERVAL: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct Stats {
    #[serde(default)]
    cpu: Option<u64>,
    #[serde(default)]
    memory: Option<[u64; 2]>,
    #[serde(default)]
    network: Option<[u64; 2]>,
    #[serde(default)]
    disk: Option<[u64; 2]>,
}

impl Stats {
    /// 内容来自对端，说不通的数字按没有处理。
    fn checked(mut self) -> Self {
        self.cpu = self.cpu.filter(|&n| n <= 100);
        self.memory = self
            .memory
            .filter(|&[used, total]| total > 0 && used <= total);
        self
    }
}

/// 此刻要读什么。
#[derive(Clone, Debug, PartialEq)]
struct Target {
    place: Place,
    stats: bool,
    branch: bool,
}

#[derive(Default)]
pub(super) struct RemoteStats {
    target: Option<Target>,
    /// 属于 `target` 那台主机的最近一次结果；换主机时清掉。
    latest: Option<Result<Stats, RpcError>>,
    stats_at: Option<Instant>,
    branch_at: Option<Instant>,
    running: Option<Arc<AtomicBool>>,
    refresh: Option<async_channel::Sender<()>>,
}

fn due(at: Option<Instant>, interval: Duration) -> bool {
    at.is_none_or(|at| at.elapsed() >= interval)
}

impl RemoteStats {
    fn aim(&mut self, target: Option<Target>) {
        if self.target == target {
            return;
        }
        if let Some(running) = self.running.take() {
            running.store(true, Ordering::Relaxed);
        }
        let host = |t: &Option<Target>| {
            t.as_ref()
                .map(|t| (t.place.plugin_id.clone(), t.place.host_id.clone()))
        };
        if host(&self.target) != host(&target) {
            self.latest = None;
        }
        self.stats_at = None;
        self.branch_at = None;
        self.target = target;
        if let Some(refresh) = &self.refresh {
            let _ = refresh.try_send(());
        }
    }

    /// 到时间该读的内容，并记下这次读取的时刻。
    fn next(&mut self) -> Option<Target> {
        let mut job = self.target.clone()?;
        job.stats &= due(self.stats_at, INTERVAL);
        job.branch &= due(self.branch_at, BRANCH_INTERVAL);
        let now = Some(Instant::now());
        if job.stats {
            self.stats_at = now;
        }
        if job.branch {
            self.branch_at = now;
        }
        (job.stats || job.branch).then_some(job)
    }
}

fn gate(host: Option<&RemoteHost>) -> Option<ErrorCode> {
    match host {
        Some(host) if host.state == RemoteHostState::Online => {
            (!host.supports(FEATURE)).then_some(ErrorCode::Unsupported)
        }
        _ => Some(ErrorCode::HostOffline),
    }
}

fn fetch_stats(place: &Place, stop: &AtomicBool) -> Result<Stats, RpcError> {
    let reply = place.call_until("system.stats", json!({}), &[], TIMEOUT, stop)?;
    serde_json::from_value::<Stats>(reply.result)
        .map(Stats::checked)
        .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))
}

fn fetch_branch(place: &Place, stop: &AtomicBool) -> Result<Option<String>, RpcError> {
    let reply = place.call_until("telemetry.git_branch", json!({}), &[], TIMEOUT, stop)?;
    Ok(reply.result["branch"]
        .as_str()
        .filter(|name| name.len() <= 1024 && !name.chars().any(char::is_control))
        .map(str::to_owned))
}

/// 信息栏里一项远程数据；`note` 是没有数值的原因。
pub(super) struct Metric {
    pub value: Option<u64>,
    pub note: Option<String>,
}

impl Workspace {
    /// 前台远程标签所在的项目；本机标签返回 `None`。弹窗打开时仍以该标签为准，免得闪回本机数字。
    pub(super) fn remote_tab_place(&self) -> Option<Place> {
        let tab = self.tab(self.desktop.focus()?)?;
        Some(tab.remote.as_ref()?.place())
    }

    pub(super) fn remote_tab_host(&self) -> Option<&RemoteHost> {
        let place = self.remote_tab_place()?;
        self.remote.find_host(&place.plugin_id, &place.host_id)
    }

    /// 每次绘制时调用，只在信息栏看得见这些条目时才读对方。
    pub(super) fn wake_remote_stats(&mut self) {
        let shown = |wanted: fn(usize) -> bool| {
            self.bar_height() > 0. && self.prefs.appearance.info_items().any(wanted)
        };
        let target = self.remote_tab_place().and_then(|place| {
            let host = self.remote.find_host(&place.plugin_id, &place.host_id);
            let online = host.is_some_and(|h| h.state == RemoteHostState::Online);
            let target = Target {
                stats: gate(host).is_none() && shown(|id| matches!(id, 6 | 7 | 11..=14)),
                branch: online && shown(|id| id == BRANCH_ITEM),
                place,
            };
            (target.stats || target.branch).then_some(target)
        });
        self.preferences.remote_stats.aim(target);
    }

    pub(crate) fn start_remote_stats(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.preferences.remote_stats.refresh = Some(sender);
        cx.spawn_in(window, async move |view, cx| {
            loop {
                let Ok(job) = view.update_in(cx, |ui, window, _| {
                    if !window.is_visible() || !window.is_window_active() {
                        return None;
                    }
                    let state = &mut ui.preferences.remote_stats;
                    let job = state.next()?;
                    let stop = Arc::new(AtomicBool::new(false));
                    state.running = Some(stop.clone());
                    Some((job, stop))
                }) else {
                    break;
                };
                if let Some((job, stop)) = job {
                    let (job, stop, stats, branch) = cx
                        .background_executor()
                        .spawn(async move {
                            let stats = job.stats.then(|| fetch_stats(&job.place, &stop));
                            let branch = job.branch.then(|| fetch_branch(&job.place, &stop));
                            (job, stop, stats, branch)
                        })
                        .await;
                    let saved = view.update(cx, |ui, cx| {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        ui.preferences.remote_stats.running = None;
                        let mut changed = false;
                        if stats.is_some() && ui.preferences.remote_stats.latest != stats {
                            ui.preferences.remote_stats.latest = stats;
                            changed = true;
                        }
                        // 读取失败时留着上次的分支名。
                        if let Some(Ok(branch)) = branch {
                            changed |= ui.set_scope_branch(&job.place.path(), branch.as_deref());
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                    if saved.is_err() {
                        break;
                    }
                }
                Self::wait_for_sample(
                    cx.background_executor().timer(Duration::from_secs(1)),
                    &refresh,
                )
                .await;
            }
        })
        .detach();
    }

    /// 前台是远程标签时，返回对方电脑的这项指标；本机标签返回 `None`。
    pub(super) fn remote_metric(&self, id: usize) -> Option<Metric> {
        self.remote_tab_place()?;
        let missing = |note: String| Metric {
            value: None,
            note: Some(note),
        };
        let explain = |err: &RpcError| missing(link::explain(err, self.prefs.lang));
        if let Some(code) = gate(self.remote_tab_host()) {
            return Some(explain(&RpcError::new(code, "")));
        }
        let unavailable = || {
            missing(
                self.t(
                    "对方电脑不提供该指标",
                    "Not available from the remote computer",
                )
                .into(),
            )
        };
        if matches!(id, 22 | 23) {
            return Some(unavailable());
        }
        let stats = match &self.preferences.remote_stats.latest {
            None => {
                return Some(missing(
                    self.t("正在读取对方电脑的状态…", "Reading the remote computer…")
                        .into(),
                ));
            }
            Some(Err(err)) => return Some(explain(err)),
            Some(Ok(stats)) => stats,
        };
        let value = match id {
            6 => stats.cpu,
            7 => stats
                .memory
                .map(|[used, total]| (100. * used as f64 / total as f64).round() as u64),
            11 | 12 => stats.network.map(|pair| pair[id - INFO_NETWORK_UP]),
            13 | 14 => stats.disk.map(|pair| pair[id - INFO_NETWORK_UP - 2]),
            _ => None,
        };
        Some(value.map_or_else(unavailable, |n| Metric {
            value: Some(n),
            note: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::link::{Reply, fake};
    use serde_json::Value;

    fn place(plugin_id: &str, host_id: &str) -> Place {
        Place {
            plugin_id: plugin_id.into(),
            host_id: host_id.into(),
            project_id: "p".into(),
            rel: String::new(),
        }
    }

    fn answering(result: Value) -> Place {
        let id = fake(move |_, _, _| {
            Ok(Reply {
                result: result.clone(),
                body: Vec::new(),
            })
        });
        place(&id, "h")
    }

    #[test]
    fn impossible_numbers_are_dropped_instead_of_shown() {
        let stop = AtomicBool::new(false);
        let good = json!({ "cpu": 12, "memory": [1, 4], "network": [5, 6], "disk": null });
        let stats = fetch_stats(&answering(good), &stop).unwrap();
        assert_eq!((stats.cpu, stats.memory), (Some(12), Some([1, 4])));
        assert_eq!((stats.network, stats.disk), (Some([5, 6]), None));
        let bad = json!({ "cpu": 900, "memory": [9, 4] });
        assert_eq!(
            fetch_stats(&answering(bad), &stop).unwrap(),
            Stats::default()
        );
        assert!(fetch_stats(&answering(json!({ "cpu": "x" })), &stop).is_err());
    }

    #[test]
    fn branch_names_with_control_characters_are_ignored() {
        let stop = AtomicBool::new(false);
        let read = |name: Value| fetch_branch(&answering(json!({ "branch": name })), &stop);
        assert_eq!(read(json!("main")).unwrap().as_deref(), Some("main"));
        assert_eq!(read(json!("a\nb")).unwrap(), None);
        assert_eq!(read(Value::Null).unwrap(), None);
    }

    #[test]
    fn numbers_from_one_computer_never_show_for_another() {
        let mut state = RemoteStats::default();
        let target = |host: &str, project: &str| {
            let mut place = place("a", host);
            place.project_id = project.into();
            Some(Target {
                place,
                stats: true,
                branch: true,
            })
        };
        assert!(state.next().is_none());
        state.aim(target("h", "p"));
        assert!(state.next().is_some());
        assert!(state.next().is_none(), "just read");
        state.latest = Some(Ok(Stats::default()));
        let stop = Arc::new(AtomicBool::new(false));
        state.running = Some(stop.clone());
        state.aim(target("h", "other"));
        assert!(stop.load(Ordering::Relaxed));
        assert!(state.latest.is_some(), "same computer");
        assert!(state.next().is_some(), "another project is read at once");
        state.aim(target("h2", "p"));
        assert!(state.latest.is_none());
    }
}
