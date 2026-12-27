//! One sequential sampler per workspace. Only the small snapshot crosses into GPUI.
use std::{
    collections::BTreeMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use sysinfo::{
    CpuRefreshKind, DiskRefreshKind, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System,
};

#[cfg(test)]
mod tests;

#[cfg(windows)]
use super::windows::resources as win;

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Stats {
    pub(crate) physical: Option<(u64, u64)>,
    pub(crate) cpu: Option<u64>,
    pub(crate) memory: Option<u32>,
    pub(crate) app: Option<super::app_memory::Usage>,
    pub(crate) gpu: Option<u64>,
    pub(crate) vram: Option<u64>,
    pub(crate) vram_total: Option<u64>,
    pub(crate) committed: Option<(u64, u64)>,
    pub(crate) rates: [Option<u64>; 4],
}

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Machine {
    pub(crate) host: String,
    pub(crate) os: String,
    pub(crate) ip: Option<String>,
    pub(crate) processors: Option<(usize, usize)>,
    pub(crate) uptime: u64,
    pub(crate) disk: Option<(String, u64, u64)>,
    pub(crate) threads: Vec<u8>,
    pub(crate) available: u64,
    pub(crate) free: u64,
    pub(crate) cache: Option<u64>,
    pub(crate) today: [u64; 2],
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct TopProcess {
    pub(crate) pid: u32,
    pub(crate) command: String,
    pub(crate) memory: Option<f32>,
    pub(crate) icon: Option<std::sync::Arc<[u8]>>,
    pub(crate) name: String,
    pub(crate) cpu: f32,
    pub(crate) mib: u64,
}

#[derive(Default, Clone)]
pub(crate) struct Snapshot {
    pub(crate) stats: Stats,
    pub(crate) app_at: Option<Instant>,
    pub(crate) machine: Machine,
    pub(crate) top: Vec<TopProcess>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Demand {
    pub(crate) cpu: bool,
    pub(crate) memory: bool,
    pub(crate) app: bool,
    pub(crate) network: bool,
    pub(crate) disk: bool,
    pub(crate) gpu: bool,
    pub(crate) top: bool,
    pub(crate) system: bool,
}

#[derive(Default)]
struct Clock {
    last: Option<Instant>,
    warming: bool,
}

impl Clock {
    // Delta counters need a second observation before their normal, slower cadence.
    fn due(&mut self, enabled: bool, now: Instant, interval: Duration, delta: bool) -> bool {
        if !enabled {
            *self = Self::default();
            return false;
        }
        let period = if self.warming {
            Duration::from_secs(1)
        } else {
            interval
        };
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < period)
        {
            return false;
        }
        self.warming = delta && self.last.is_none();
        self.last = Some(now);
        true
    }
}

#[derive(Default)]
struct Throughput {
    at: Option<Instant>,
    totals: BTreeMap<String, [u64; 2]>,
}

impl Throughput {
    // A newly attached device's lifetime total is not traffic in this interval.
    fn sample(
        &mut self,
        now: Instant,
        devices: impl Iterator<Item = (String, [u64; 2])>,
    ) -> [Option<u64>; 2] {
        let mut delta = [0_u64; 2];
        let mut paired = false;
        let mut next = BTreeMap::new();
        for (key, current) in devices {
            if let Some(old) = self.totals.get(&key)
                && current[0] >= old[0]
                && current[1] >= old[1]
            {
                paired = true;
                for i in 0..2 {
                    delta[i] = delta[i].saturating_add(current[i] - old[i]);
                }
            }
            next.insert(key, current);
        }
        self.totals = next;
        let elapsed = self
            .at
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f64());
        match elapsed {
            Some(seconds) if paired && seconds > 0. => {
                delta.map(|n| Some((n as f64 / seconds).round() as u64))
            }
            _ => [None; 2],
        }
    }
}

#[derive(Default)]
pub(crate) struct DailyTraffic {
    baseline: Option<(jiff::civil::Date, [u64; 2])>,
}

impl DailyTraffic {
    fn record(&mut self, day: jiff::civil::Date, totals: [u64; 2]) -> [u64; 2] {
        if let Some((date, start)) = self.baseline
            && date == day
            && totals[0] >= start[0]
            && totals[1] >= start[1]
        {
            return [totals[0] - start[0], totals[1] - start[1]];
        }
        self.baseline = Some((day, totals));
        [0; 2]
    }
}

#[derive(Default, Clone)]
struct Presentation {
    name: Option<String>,
    icon: Option<std::sync::Arc<[u8]>>,
}
type Presentations = BTreeMap<std::path::PathBuf, Presentation>;

#[derive(Default)]
pub(crate) struct Sampler {
    system: System,
    ranking: Option<System>,
    daily: DailyTraffic,
    presentations: Presentations,
    #[cfg(windows)]
    memory_counters: Option<win::Memory>,
    own: Option<System>,
    networks: Networks,
    disks: Disks,
    traffic: Throughput,
    io: Throughput,
    #[cfg(windows)]
    graphics: Option<win::Graphics>,
    cpu: Clock,
    ram: Clock,
    app: Clock,
    network: Clock,
    disk: Clock,
    gpu: Clock,
    processes: Clock,
    machine: Clock,
    cached: Snapshot,
}

const SLOW: Duration = Duration::from_secs(8);
const MIN: Duration = Duration::from_secs(1);
const APP: Duration = Duration::from_secs(5);

impl Sampler {
    pub(crate) fn resume(daily: DailyTraffic) -> Self {
        Self {
            daily,
            ..Self::default()
        }
    }

    // Release system handles and process data when idle, retaining only the daily baseline.
    pub(crate) fn pause(self) -> DailyTraffic {
        self.daily
    }

    pub(crate) fn warming(&self) -> bool {
        self.cpu.warming
            || self.network.warming
            || self.disk.warming
            || self.gpu.warming
            || self.processes.warming
    }

    pub(crate) fn sample(&mut self, want: Demand, now: Instant) -> Snapshot {
        self.cpu_memory(want, now);
        self.update_processes(want, now);
        self.update_network_and_host(want, now);
        self.update_disk(want, now);
        #[cfg(windows)]
        self.update_gpu(want, now);
        self.cached.clone()
    }

    fn cpu_memory(&mut self, want: Demand, now: Instant) {
        let stats = &mut self.cached.stats;
        if self.cpu.due(want.cpu, now, MIN, true) {
            self.system.refresh_cpu_usage();
            let n = self.system.global_cpu_usage();
            self.cached.machine.threads = self
                .system
                .cpus()
                .iter()
                .map(|c| c.cpu_usage().round().clamp(0., 100.) as u8)
                .collect();
            stats.cpu = (!self.cpu.warming && !self.system.cpus().is_empty() && n.is_finite())
                .then(|| n.clamp(0., 100.).round() as u64);
        }
        if self.ram.due(want.memory, now, MIN, false) {
            self.system.refresh_memory();
            let total = self.system.total_memory();
            let used = self.system.used_memory().min(total);
            let m = &mut self.cached.machine;
            m.available = self.system.available_memory().min(total);
            m.free = self.system.free_memory().min(total);
            #[cfg(not(windows))]
            {
                m.cache = Some(total.saturating_sub(used).saturating_sub(m.free));
            }
            #[cfg(windows)]
            {
                if self.memory_counters.is_none() {
                    self.memory_counters = win::Memory::new();
                }
                m.cache = self
                    .memory_counters
                    .as_mut()
                    .and_then(win::Memory::sample)
                    .map(|[cache, free]| {
                        m.free = free.min(total);
                        cache.min(total)
                    });
            }
            stats.physical = (total > 0).then_some((used, total));
            stats.memory = stats
                .physical
                .map(|(used, total)| (100. * used as f64 / total as f64).round() as u32);
            #[cfg(windows)]
            {
                stats.committed = win::committed();
            }
        }
        if !want.cpu {
            stats.cpu = None;
            self.cached.machine.threads.clear();
        }
        if !want.memory {
            #[cfg(windows)]
            {
                self.memory_counters = None;
            }
            stats.memory = None;
            stats.physical = None;
            stats.committed = None;
        }
    }

    fn update_processes(&mut self, want: Demand, now: Instant) {
        let stats = &mut self.cached.stats;
        if self.app.due(want.app, now, APP, false) {
            let own = self.own.get_or_insert_with(System::new);
            stats.app = super::app_memory::measure(own);
        }
        if self.processes.due(want.top, now, SLOW, true) {
            let ranking = self.ranking.get_or_insert_with(System::new);
            ranking.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .without_tasks(),
            );
            self.cached.top = if self.processes.warming {
                Vec::new()
            } else {
                top_processes(ranking, &mut self.presentations)
            };
        }
        if !want.app {
            stats.app = None;
            self.own = None;
        }
        if !want.top {
            self.cached.top.clear();
            self.ranking = None;
            self.presentations.clear();
        }

        self.cached.app_at = self.app.last;
    }

    fn update_network_and_host(&mut self, want: Demand, now: Instant) {
        let stats = &mut self.cached.stats;
        let network = self.network.due(want.network, now, MIN, true);
        let machine = self.machine.due(want.system, now, SLOW, false);
        if network || machine {
            self.networks.refresh(true);
        }
        if network {
            let pair = self.traffic.sample(
                now,
                self.networks.iter().map(|(name, data)| {
                    (
                        name.clone(),
                        [data.total_transmitted(), data.total_received()],
                    )
                }),
            );
            let totals = self
                .traffic
                .totals
                .values()
                .fold([0u64; 2], |[a, b], pair| {
                    [a.saturating_add(pair[0]), b.saturating_add(pair[1])]
                });
            self.cached.machine.today = self.daily.record(jiff::Zoned::now().date(), totals);
            stats.rates[..2].copy_from_slice(&pair);
        }
        if machine {
            if self.system.cpus().is_empty() {
                self.system.refresh_cpu_list(CpuRefreshKind::nothing());
            }
            let threads = self.system.cpus().len();
            let info = &mut self.cached.machine;
            info.processors = System::physical_core_count()
                .filter(|&n| n > 0 && n <= threads)
                .or_else(|| (threads > 0).then_some(threads))
                .map(|n| (n, threads));
            info.ip = self
                .networks
                .values()
                .flat_map(|data| data.ip_networks())
                .filter_map(|net| match net.addr {
                    IpAddr::V4(ip)
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() =>
                    {
                        Some(ip)
                    }
                    _ => None,
                })
                .min_by_key(|ip| (!ip.is_private(), *ip))
                .map(|ip| ip.to_string());
            info.os = System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into());
            info.host = System::host_name().unwrap_or_else(|| "—".into());
            info.uptime = System::uptime();
        }
        if !want.network && self.traffic.at.is_some() {
            self.traffic = Throughput::default();
            stats.rates[..2].fill(None);
        }

        if !want.system {
            let machine = &mut self.cached.machine;
            machine.ip = None;
            machine.processors = None;
            machine.host.clear();
            machine.os.clear();
            machine.uptime = 0;
        }
    }

    fn update_disk(&mut self, want: Demand, now: Instant) {
        let stats = &mut self.cached.stats;
        if self.disk.due(want.disk, now, SLOW, true) {
            self.disks.refresh_specifics(
                true,
                DiskRefreshKind::nothing().with_storage().with_io_usage(),
            );
            self.cached.machine.disk = disk_totals(&self.disks);
            let pair = self.io.sample(
                now,
                self.disks.list().iter().filter_map(|d| {
                    let usage = d.usage();
                    let bytes = [usage.total_read_bytes, usage.total_written_bytes];
                    // Unsupported I/O counters also read as 0/0 on some volumes.
                    (bytes != [0, 0])
                        .then(|| (d.mount_point().to_string_lossy().into_owned(), bytes))
                }),
            );
            stats.rates[2..].copy_from_slice(&pair);
        }
        if !want.disk && self.io.at.is_some() {
            self.io = Throughput::default();
            self.disks = Disks::new();
            self.cached.machine.disk = None;
            stats.rates[2..].fill(None);
        }
    }

    #[cfg(windows)]
    fn update_gpu(&mut self, want: Demand, now: Instant) {
        let stats = &mut self.cached.stats;
        if self.gpu.due(want.gpu, now, SLOW, true) {
            stats.gpu = None;
            stats.vram = None;
            stats.vram_total = None;
            if self.graphics.is_none() {
                self.graphics = win::Graphics::new();
            }
            if let Some(query) = &mut self.graphics {
                query.sample_graphics(stats);
            }
        } else if !want.gpu {
            self.graphics = None;
            stats.gpu = None;
            stats.vram = None;
            stats.vram_total = None;
        }
    }
}

fn disk_totals(disks: &Disks) -> Option<(String, u64, u64)> {
    let mut types = std::collections::BTreeSet::new();
    let (mut used, mut total) = (0u64, 0u64);
    for disk in disks.list().iter().filter(|d| d.total_space() > 0) {
        let fs = disk.file_system().to_string_lossy();
        if !fs.is_empty() {
            types.insert(fs);
        }
        total = total.saturating_add(disk.total_space());
        used = used.saturating_add(disk.total_space().saturating_sub(disk.available_space()));
    }
    (total > 0).then(|| {
        (
            types.into_iter().collect::<Vec<_>>().join(" / "),
            used,
            total,
        )
    })
}

fn top_processes(system: &mut System, cache: &mut Presentations) -> Vec<TopProcess> {
    use sysinfo::UpdateKind;
    system.refresh_memory();
    let total = system.total_memory();
    let mut rows: Vec<_> = system
        .processes()
        .iter()
        .filter(|(pid, p)| pid.as_u32() != 0 && !p.name().is_empty() && p.cpu_usage().is_finite())
        .collect();
    rows.sort_unstable_by(|(ida, a), (idb, b)| {
        b.cpu_usage()
            .total_cmp(&a.cpu_usage())
            .then_with(|| b.memory().cmp(&a.memory()))
            .then(ida.cmp(idb))
    });
    let ids: Vec<_> = rows.into_iter().take(5).map(|(pid, _)| *pid).collect();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&ids),
        false,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
    if cache.len() + ids.len() > 96 {
        cache.clear();
    }
    ids.into_iter()
        .filter_map(|pid| {
            let p = system.process(pid)?;
            let presentation = p
                .exe()
                .map(|path| {
                    cache
                        .entry(path.into())
                        .or_insert_with(|| presentation(path))
                        .clone()
                })
                .unwrap_or_default();
            Some(TopProcess {
                pid: pid.as_u32(),
                icon: presentation.icon,
                command: p
                    .cmd()
                    .iter()
                    .map(|arg| arg.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                memory: (total > 0).then(|| (100. * p.memory() as f32 / total as f32).min(100.)),
                name: presentation.name.unwrap_or_else(|| {
                    p.name()
                        .to_string_lossy()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(80)
                        .collect()
                }),
                cpu: p.cpu_usage().max(0.),
                mib: p.memory() / 1_048_576,
            })
        })
        .collect()
}

fn presentation(path: &std::path::Path) -> Presentation {
    #[cfg(windows)]
    {
        Presentation {
            name: win::windows_file_display_name(path),
            icon: win::windows_file_icon_bmp(path).map(Into::into),
        }
    }
    #[cfg(not(windows))]
    {
        Presentation {
            name: path.file_stem().map(|n| n.to_string_lossy().into_owned()),
            icon: None,
        }
    }
}
