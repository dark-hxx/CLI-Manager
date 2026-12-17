//! Native per-second counters. Keep one query alive between samples; never run a shell.
use super::Stats;
use std::ops::Range;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::*;

const PATHS: [&str; 4] = [
    r"\Network Interface(*)\Bytes Sent/sec",
    r"\Network Interface(*)\Bytes Received/sec",
    r"\PhysicalDisk(_Total)\Disk Read Bytes/sec",
    r"\PhysicalDisk(_Total)\Disk Write Bytes/sec",
];

pub(super) struct Query {
    handle: PDH_HQUERY,
    counters: [PDH_HCOUNTER; 4],
}

// SAFETY: PDH handles are not thread-affine. Only the owning, sequential sampler
// accesses this query and its counters. No pointers into a result buffer escape.
unsafe impl Send for Query {}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: a successful OpenQuery transfers ownership of all counters to us.
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}

impl Query {
    pub(super) fn new() -> Option<Self> {
        Self::open(PATHS)
    }

    pub(super) fn graphics() -> Option<Self> {
        Self::open([
            r"\GPU Engine(*)\Utilization Percentage",
            r"\GPU Adapter Memory(*)\Dedicated Usage",
            r"\GPU Process Memory(*)\Dedicated Usage",
            r"\GPU Process Memory(*)\Shared Usage",
        ])
    }

    fn open(paths: [&str; 4]) -> Option<Self> {
        let mut handle = null_mut();
        // SAFETY: null data source selects local real-time counters.
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            return None;
        }
        let counters = paths.map(|path| {
            if path.is_empty() {
                return null_mut();
            }
            let mut counter = null_mut();
            let name: Vec<_> = path.encode_utf16().chain([0]).collect();
            // SAFETY: name is terminated and valid through the call.
            if unsafe { PdhAddEnglishCounterW(handle, name.as_ptr(), 0, &mut counter) } == 0 {
                counter
            } else {
                null_mut()
            }
        });
        Some(Self { handle, counters })
    }
    pub(super) fn sample_graphics(&mut self, stats: &mut Stats) {
        // SAFETY: owned query, never sampled concurrently.
        if unsafe { PdhCollectQueryData(self.handle) } != 0 {
            return;
        }
        let prefix = pid_prefix(std::process::id());
        // Keep the existing system metric separate. A process can use multiple
        // engines concurrently; its utilization is the busiest engine, not their sum.
        if let Some((system, app)) = with_items(self.counters[0], PDH_FMT_DOUBLE, |items, names| {
            engine_usage(items.iter().filter_map(|item| {
                let value = &item.FmtValue;
                if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
                    return None;
                }
                // SAFETY: PDH_FMT_DOUBLE was requested and the sample is valid.
                let percent = unsafe { value.Anonymous.doubleValue };
                Some((matches_pid(item, &names, &prefix), percent))
            }))
        }) {
            stats.gpu = system;
            stats.app_gpu.busiest_percent = app;
        }
        stats.vram = sum(self.counters[1], None);
        stats.app_gpu.dedicated_bytes = sum(self.counters[2], Some(&prefix));
        stats.app_gpu.shared_bytes = sum(self.counters[3], Some(&prefix));
    }

    pub(super) fn sample(&mut self) -> [Option<u64>; 4] {
        // SAFETY: the query remains owned by this sampler.
        if unsafe { PdhCollectQueryData(self.handle) } != 0 {
            return [None; 4];
        }
        std::array::from_fn(|i| {
            let h = self.counters[i];
            if h.is_null() {
                return None;
            }
            if i < 2 {
                return sum(h, None);
            }
            let mut value = PDH_FMT_COUNTERVALUE::default();
            // SAFETY: an individual physical-disk counter, with a sized output buffer.
            let rc =
                unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_LARGE, null_mut(), &mut value) };
            if rc == 0 { bytes(&value) } else { None }
        })
    }
}

fn bytes(value: &PDH_FMT_COUNTERVALUE) -> Option<u64> {
    if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    // SAFETY: both callers requested PDH_FMT_LARGE and checked the status.
    u64::try_from(unsafe { value.Anonymous.largeValue }).ok()
}

fn pid_prefix(pid: u32) -> Vec<u16> {
    format!("pid_{pid}_").encode_utf16().collect()
}

fn matches_pid(item: &PDH_FMT_COUNTERVALUE_ITEM_W, names: &Range<usize>, prefix: &[u16]) -> bool {
    let start = item.szName as usize;
    if !names.contains(&start)
        || !start.is_multiple_of(2)
        || names.end - start < size_of_val(prefix)
    {
        return false;
    }
    // SAFETY: only compare a fixed-length prefix in the name area of this live
    // PDH allocation. The trailing underscore excludes longer PIDs and child processes.
    unsafe { std::slice::from_raw_parts(item.szName, prefix.len()) == prefix }
}

fn engine_usage(samples: impl Iterator<Item = (bool, f64)>) -> (Option<u64>, Option<f64>) {
    let mut total = None;
    let mut busiest = None;
    for (ours, n) in samples {
        if n.is_finite() && n >= 0. {
            *total.get_or_insert(0.0_f64) += n;
            if ours {
                busiest = Some(n.max(busiest.unwrap_or(0.)).min(100.));
            }
        }
    }
    (total.map(|v| v.round().min(100.) as u64), busiest)
}

fn sum(counter: PDH_HCOUNTER, prefix: Option<&[u16]>) -> Option<u64> {
    with_items(counter, PDH_FMT_LARGE, |items, names| {
        sum_bytes(items, names, prefix)
    })?
}

fn sum_bytes(
    items: &[PDH_FMT_COUNTERVALUE_ITEM_W],
    names: Range<usize>,
    prefix: Option<&[u16]>,
) -> Option<u64> {
    let mut values = items
        .iter()
        .filter(|item| prefix.is_none_or(|p| matches_pid(item, &names, p)))
        .map(|item| bytes(&item.FmtValue));
    // Missing instances are unavailable, not a measured zero. Sum all adapters.
    let first = values.next()??;
    values.try_fold(first, |sum, value| sum.checked_add(value?))
}

fn with_items<T>(
    counter: PDH_HCOUNTER,
    format: u32,
    read: impl FnOnce(&[PDH_FMT_COUNTERVALUE_ITEM_W], Range<usize>) -> T,
) -> Option<T> {
    if counter.is_null() {
        return None;
    }
    let mut size = 0;
    let mut count = 0;
    // SAFETY: first query only requests the required size; names follow the array
    // in the same caller-owned, aligned allocation.
    let rc =
        unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, null_mut()) };
    if rc != PDH_MORE_DATA || size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let len = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
    let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); len];
    // SAFETY: allocation covers size bytes; a changing interface list can fail this
    // sample, in which case the buffer is discarded rather than read.
    let rc = unsafe {
        PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, items.as_mut_ptr())
    };
    if rc != 0 || count == 0 {
        return None;
    }
    let samples = items.get(..count as usize)?;
    let base = items.as_ptr() as usize;
    let end = base + (size as usize).min(size_of_val(items.as_slice()));
    Some(read(samples, base + size_of_val(samples)..end))
}

pub(super) fn top_memory() -> Vec<(String, u64)> {
    let Some(query) = Query::open([r"\Process(*)\Working Set", "", "", ""]) else {
        return vec![];
    };
    let counter = query.counters[0];
    // SAFETY: local, owned query. No process handles or command lines are accessed.
    if counter.is_null() || unsafe { PdhCollectQueryData(query.handle) } != 0 {
        return vec![];
    }
    let mut size = 0;
    let mut count = 0;
    // SAFETY: size-only request, followed by a bounded aligned allocation.
    if unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut size, &mut count, null_mut())
    } != PDH_MORE_DATA
        || size == 0
        || size > 4 * 1024 * 1024
    {
        return vec![];
    }
    let len = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
    let mut buf = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); len];
    // SAFETY: buffer size covers the requested byte count. Reject a changing result.
    if unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut size,
            &mut count,
            buf.as_mut_ptr(),
        )
    } != 0
        || count as usize > len
    {
        return vec![];
    }
    let end = buf.as_ptr() as usize + size_of_val(buf.as_slice());
    let mut rows = Vec::new();
    for item in &buf[..count as usize] {
        let Some(value) = bytes(&item.FmtValue) else {
            continue;
        };
        let start = item.szName as usize;
        if start < buf.as_ptr() as usize + count as usize * size_of_val(item)
            || start >= end
            || !start.is_multiple_of(2)
        {
            continue;
        }
        // SAFETY: PDH stores terminated UTF-16 names following the item array.
        // Bound every read to this allocation, and never read past the terminator.
        let mut units = Vec::new();
        for i in 0..((end - start) / 2).min(260) {
            let unit = unsafe { *item.szName.add(i) };
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        let name = String::from_utf16_lossy(&units);
        if !name.is_empty() && name != "_Total" && name != "Idle" {
            rows.push((name, value / 1_048_576));
        }
    }
    rows.sort_unstable_by_key(|v| std::cmp::Reverse(v.1));
    rows.truncate(5);
    rows
}

#[test]
fn gpu_utilization_uses_busiest_matching_engine_not_the_machine_total() {
    let busy = [(false, 80.), (true, 24.25), (true, 9.), (true, f64::NAN)];
    assert_eq!(engine_usage(busy.into_iter()), (Some(100), Some(24.25)));
    assert_eq!(engine_usage([(false, 55.)].into_iter()), (Some(55), None));
    assert_eq!(engine_usage([(true, 0.)].into_iter()), (Some(0), Some(0.)));
    assert_eq!(engine_usage([(true, -1.)].into_iter()), (None, None));
}

#[test]
fn gpu_memory_matches_exact_pid_across_adapters_and_rejects_short_names() {
    let mut names: Vec<u16> = "pid_12_luid_a\0pid_12_luid_b\0pid_123_luid_a\0"
        .encode_utf16()
        .collect();
    let bounds = names.as_ptr_range();
    let range = bounds.start as usize..bounds.end as usize;
    let mut rows = [PDH_FMT_COUNTERVALUE_ITEM_W::default(); 3];
    for (row, (offset, value)) in rows.iter_mut().zip([(0, 10), (14, 20), (28, 1000)]) {
        row.szName = names[offset..].as_mut_ptr();
        row.FmtValue.CStatus = PDH_CSTATUS_VALID_DATA;
        row.FmtValue.Anonymous.largeValue = value;
    }
    let prefix = pid_prefix(12);
    assert_eq!(sum_bytes(&rows, range.clone(), Some(&prefix)), Some(30));
    assert_eq!(sum_bytes(&rows, range.clone(), Some(&pid_prefix(1))), None);
    assert_eq!(sum_bytes(&rows, range.clone(), None), Some(1030));
    assert!(!matches_pid(
        &rows[0],
        &(range.start..range.start + 4),
        &prefix
    ));
    rows[1].FmtValue.CStatus = PDH_CSTATUS_INVALID_DATA;
    assert_eq!(sum_bytes(&rows, range, Some(&prefix)), None);
}

#[test]
fn counters_warm_up_without_publishing_an_invented_rate() {
    let Some(mut query) = Query::new() else {
        return;
    };
    let first = query.sample();
    std::thread::sleep(std::time::Duration::from_millis(280));
    let second = query.sample();
    eprintln!("PDH bytes/s: {first:?} -> {second:?}");
    assert!(first.iter().all(Option::is_none));
}
