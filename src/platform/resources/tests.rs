use super::*;

fn all() -> Demand {
    Demand {
        cpu: true,
        memory: true,
        app: true,
        network: true,
        disk: true,
        gpu: true,
        top: true,
        system: true,
    }
}

#[test]
fn added_removed_and_reset_interfaces_do_not_spike() {
    let t = Instant::now();
    let mut counter = Throughput::default();
    let mut sample = |sec, devices: &[(&str, [u64; 2])]| {
        counter.sample(
            t + Duration::from_secs(sec),
            devices.iter().map(|&(k, v)| (k.into(), v)),
        )
    };
    assert_eq!(
        sample(0, &[("a", [300, 200]), ("b", [800, 200])]),
        [None; 2]
    );
    assert_eq!(
        sample(2, &[("a", [400, 600]), ("c", [10000, 6000])]),
        [Some(50), Some(200)]
    );
    assert_eq!(
        sample(4, &[("a", [4, 2]), ("c", [10000, 6000])]),
        [Some(0); 2]
    );
    assert_eq!(
        sample(6, &[("a", [9, 6]), ("c", [10003, 6010])]),
        [Some(4), Some(7)]
    );
    assert_eq!(sample(7, &[]), [None; 2]);
    assert_eq!(sample(8, &[("a", [100, 600])]), [None; 2]);
}

#[test]
fn clocks_do_not_repeat_expensive_work_on_manual_refresh() {
    let mut clock = Clock::default();
    let start = Instant::now();
    let mut due = |s, enabled| clock.due(enabled, start + Duration::from_secs(s), SLOW, true);
    assert!(due(0, true));
    assert!(!due(0, true));
    assert!(due(1, true));
    assert!(!due(8, true));
    assert!(due(9, true));
    assert!(!due(10, false));
    assert!(due(10, true));
    assert!(due(11, true));
}

#[test]
fn memory_only_skips_disk_process_list_and_cpu() {
    let mut worker = Sampler::default();
    let now = Instant::now();
    let result = worker.sample(
        Demand {
            memory: true,
            ..Demand::default()
        },
        now,
    );
    assert!(result.stats.memory.is_some_and(|x| x <= 100));
    assert!(result.stats.app.is_none());
    assert!(worker.system.processes().is_empty() && worker.ranking.is_none());
    assert!(worker.cpu.last.is_none() && worker.gpu.last.is_none());
    assert!(worker.disks.list().is_empty() && worker.networks.list().is_empty());
    assert!(!worker.warming());
}

#[test]
fn real_snapshots_warm_up_reuse_and_stop() {
    let mut worker = Sampler::default();
    let start = Instant::now();
    let sample = worker.sample(all(), start);
    assert!(worker.warming());
    assert!(sample.stats.cpu.is_none() && sample.top.is_empty());
    assert!(sample.stats.rates.iter().all(Option::is_none));
    assert!(sample.stats.app.is_some_and(|n| n.main.bytes > 0));
    assert!(
        sample
            .stats
            .physical
            .is_some_and(|(used, total)| used <= total && total > 0)
    );
    assert!(
        sample
            .machine
            .processors
            .is_some_and(|(c, t)| c > 0 && c <= t)
    );
    assert!(
        sample
            .machine
            .disk
            .is_some_and(|(_, used, total)| used <= total && total > 0)
    );
    // Give the OS real CPU deltas, but drive cache expiry with the explicit
    // clock. Initial PDH enumeration can itself take longer than the app TTL.
    std::thread::sleep(MIN);
    let now = start + MIN;
    let next = worker.sample(all(), now);
    assert!(!worker.warming());
    assert!(next.stats.cpu.is_some_and(|p| p <= 100));
    assert_eq!(
        next.machine.threads.len(),
        next.machine.processors.unwrap().1
    );
    assert!(next.machine.threads.iter().all(|n| *n <= 100));
    assert!(next.machine.available <= next.stats.physical.unwrap().1);
    assert!(
        next.top
            .iter()
            .all(|item| item.pid > 0 && item.memory.is_some_and(|n| (0.0..=100.0).contains(&n)))
    );
    assert!(!next.top.is_empty() && next.top.len() <= 5);
    assert!(next.top.windows(2).all(|w| w[0].cpu >= w[1].cpu));
    assert!(
        next.stats
            .rates
            .into_iter()
            .flatten()
            .all(|rate| rate < u64::MAX)
    );
    eprintln!(
        "Valid network / disk / GPU: {} / {} / {}",
        next.stats.rates[0].is_some(),
        next.stats.rates[2].is_some(),
        next.stats.gpu.is_some()
    );
    eprintln!(
        "VRAM used / total: {:?} / {:?}",
        next.stats.vram, next.stats.vram_total
    );
    #[cfg(not(windows))]
    assert!(
        next.stats.gpu.is_none()
            && next.stats.vram.is_none()
            && next.stats.vram_total.is_none()
            && next.stats.committed.is_none()
    );
    let cached = worker.sample(all(), now + MIN);
    assert_eq!(worker.processes.last, Some(now));
    assert_eq!(worker.disk.last, Some(now));
    assert_eq!(cached.top, next.top);
    assert_eq!(cached.stats.app, next.stats.app);
    assert_eq!(cached.app_at, next.app_at);
    let renewed = worker.sample(all(), start + APP);
    assert_eq!(renewed.app_at, Some(start + APP));
    assert_eq!(worker.disk.last, Some(now));
    let paused = worker.sample(Demand::default(), start + APP);
    assert!(paused.stats == Stats::default() && paused.top.is_empty());
    assert!(paused.machine.disk.is_none() && worker.ranking.is_none());
    let resumed = worker.sample(all(), now + Duration::from_secs(10));
    assert!(resumed.stats.cpu.is_none() && resumed.top.is_empty());
    assert!(resumed.stats.rates.iter().all(Option::is_none));
}

#[test]
fn daily_traffic_resets_on_midnight_or_counter_reset() {
    let mut traffic = DailyTraffic::default();
    let day = jiff::civil::date(2026, 12, 26);
    assert_eq!(traffic.record(day, [100, 200]), [0, 0]);
    let mut traffic = Sampler::resume(traffic).pause();
    assert_eq!(traffic.record(day, [140, 270]), [40, 70]);
    assert_eq!(traffic.record(day, [90, 280]), [0, 0]);
    assert_eq!(traffic.record(day, [95, 285]), [5, 5]);
    assert_eq!(traffic.record(day.tomorrow().unwrap(), [120, 300]), [0, 0]);
}
