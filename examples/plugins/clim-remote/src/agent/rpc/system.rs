//! `system.*`：被控端电脑的资源使用率，只有数字，不含进程名或磁盘名。
use super::{Access, Caller, Reply};
use crate::agent::AgentState;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use sysinfo::{DiskRefreshKind, Disks, MINIMUM_CPU_UPDATE_INTERVAL, Networks, System};

/// 间隔更短的请求（多台主控端同时看）共用上次结果。
const FRESH: Duration = Duration::from_secs(1);
/// 使用率和速率由两次采样的差得出，隔得太久就先补采一次，不给出很长一段时间的平均值。
const STALE: Duration = Duration::from_secs(20);
const DISK: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Stats {
    /// 百分比。
    cpu: Option<u64>,
    /// 已用与总量，字节。
    memory: Option<[u64; 2]>,
    /// 每秒发送与接收的字节数。
    network: Option<[u64; 2]>,
    /// 每秒读取与写入的字节数。
    disk: Option<[u64; 2]>,
}

struct State {
    system: System,
    networks: Networks,
    disks: Disks,
    at: Instant,
    disk_at: Instant,
    stats: Stats,
}

#[derive(Default)]
pub struct Sampler(Mutex<Option<State>>);

fn per_second(bytes: [u64; 2], elapsed: Duration) -> Option<[u64; 2]> {
    let seconds = elapsed.as_secs_f64();
    (seconds > 0.).then(|| bytes.map(|n| (n as f64 / seconds).round() as u64))
}

impl State {
    fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        let now = Instant::now();
        Self {
            system,
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list_specifics(
                DiskRefreshKind::nothing().with_io_usage(),
            ),
            at: now,
            disk_at: now,
            stats: Stats::default(),
        }
    }

    fn refresh(&mut self) {
        let now = Instant::now();
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.networks.refresh(true);
        let cpu = self.system.global_cpu_usage();
        let total = self.system.total_memory();
        let traffic = self.networks.values().fold([0u64; 2], |[up, down], net| {
            [
                up.saturating_add(net.transmitted()),
                down.saturating_add(net.received()),
            ]
        });
        self.stats.cpu = (!self.system.cpus().is_empty() && cpu.is_finite())
            .then(|| cpu.clamp(0., 100.).round() as u64);
        self.stats.memory = (total > 0).then(|| [self.system.used_memory().min(total), total]);
        self.stats.network = (!self.networks.is_empty())
            .then(|| per_second(traffic, now - self.at))
            .flatten();
        self.at = now;
        if self.stats.disk.is_none() || now - self.disk_at >= DISK {
            self.disks
                .refresh_specifics(true, DiskRefreshKind::nothing().with_io_usage());
            // 有些卷不提供读写计数，总数一直是 0。
            let mut counted = self
                .disks
                .iter()
                .map(|disk| disk.usage())
                .filter(|usage| usage.total_read_bytes > 0 || usage.total_written_bytes > 0)
                .peekable();
            self.stats.disk = counted.peek().is_some().then_some(()).and_then(|()| {
                let bytes = counted.fold([0u64; 2], |[read, written], usage| {
                    [
                        read.saturating_add(usage.read_bytes),
                        written.saturating_add(usage.written_bytes),
                    ]
                });
                per_second(bytes, now - self.disk_at)
            });
            self.disk_at = now;
        }
    }
}

impl Sampler {
    fn read(&self) -> Stats {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_none_or(|state| state.at.elapsed() > STALE) {
            *slot = Some(State::new());
            std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        } else if let Some(state) = slot.as_ref()
            && state.at.elapsed() < FRESH
        {
            return state.stats.clone();
        }
        let Some(state) = slot.as_mut() else {
            return Stats::default();
        };
        state.refresh();
        state.stats.clone()
    }
}

pub(super) fn access(method: &str) -> Option<Access> {
    (method == "system.stats").then_some(Access::View)
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    _: &str,
    _: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    let stats = state.system.read();
    if caller.cancelled() {
        return Err(RpcError::new(ErrorCode::Cancelled, "cancelled"));
    }
    Ok(json!(stats).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_reading_is_already_usable_and_repeats_are_shared() {
        let sampler = Sampler::default();
        let first = sampler.read();
        assert!(first.cpu.is_some_and(|n| n <= 100));
        assert!(
            first
                .memory
                .is_some_and(|[used, total]| used > 0 && used <= total)
        );
        assert_eq!(sampler.read(), first);
    }

    #[test]
    fn rates_are_per_second_and_never_divide_by_zero() {
        assert_eq!(
            per_second([3000, 10], Duration::from_secs(2)),
            Some([1500, 5])
        );
        assert_eq!(per_second([1, 1], Duration::ZERO), None);
    }
}
