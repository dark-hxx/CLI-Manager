//! Native per-second counters. Keep one query alive between samples; never run a shell.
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
            "",
            "",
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
    pub(super) fn sample_graphics(&mut self) -> (Option<u64>, Option<u64>) {
        // SAFETY: owned query, never sampled concurrently.
        if unsafe { PdhCollectQueryData(self.handle) } != 0 {
            return (None, None);
        }
        (
            sum(self.counters[0], true).map(|v| v.min(100)),
            sum(self.counters[1], false),
        )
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
                return sum(h, false);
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

fn sum(counter: PDH_HCOUNTER, percent: bool) -> Option<u64> {
    if counter.is_null() {
        return None;
    }
    let format = if percent {
        PDH_FMT_DOUBLE
    } else {
        PDH_FMT_LARGE
    };
    let mut size = 0;
    let mut count = 0;
    // SAFETY: first query only requests the required size; names follow the array
    // in the same caller-owned, aligned allocation. Never follow the name pointers.
    let rc =
        unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, null_mut()) };
    if rc != PDH_MORE_DATA || size == 0 || size > 1024 * 1024 {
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
    if percent {
        let mut total = None;
        for item in samples {
            if matches!(
                item.FmtValue.CStatus,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            ) {
                // SAFETY: successful double-format sample, never dereference instance names.
                let n = unsafe { item.FmtValue.Anonymous.doubleValue };
                if n.is_finite() && n >= 0. {
                    *total.get_or_insert(0.0_f64) += n;
                }
            }
        }
        return total.map(|v| v.round() as u64);
    }
    samples
        .iter()
        .try_fold(0u64, |sum, item| sum.checked_add(bytes(&item.FmtValue)?))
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
