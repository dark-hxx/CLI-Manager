//! PDH GPU counters and working-set operations are Windows-only.
use crate::platform::resources::Stats;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::{
    Performance::*,
    ProcessStatus::K32EmptyWorkingSet,
    SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    Threading::GetCurrentProcess,
};

/// PDH instance prefix and dedicated capacity of every DXGI adapter.
fn adapter_capacities() -> Option<Vec<(String, u64)>> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    // SAFETY: DXGI needs no COM apartment; the factory and adapters stay in this call.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    // SAFETY: enumeration ends with an error past the last adapter.
    (0..)
        .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
        .map(|adapter| {
            // SAFETY: the adapter is owned and live for this query.
            let desc = unsafe { adapter.GetDesc1() }.ok()?;
            let luid = desc.AdapterLuid;
            Some((
                format!("luid_0x{:08x}_0x{:08x}_", luid.HighPart, luid.LowPart),
                desc.DedicatedVideoMemory as u64,
            ))
        })
        .collect()
}

/// Virtual displays make DXGI list one card several times under different LUIDs.
/// Only adapters behind the usage counter count; an unknown one voids the total.
fn capacity_of(adapters: &[(String, u64)], instances: &[String]) -> Option<u64> {
    let known = |name: &String| adapters.iter().any(|(luid, _)| name.starts_with(luid));
    if !instances.iter().all(known) {
        return None;
    }
    let total = adapters
        .iter()
        .filter(|(luid, _)| instances.iter().any(|name| name.starts_with(luid)))
        .try_fold(0u64, |sum, (_, size)| sum.checked_add(*size))?;
    (total > 0).then_some(total)
}

pub(crate) fn committed() -> Option<(u64, u64)> {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: initialized length and writable system memory status buffer.
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 || m.ullTotalPageFile == 0 {
        return None;
    }
    Some((
        m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile) / 1_048_576,
        m.ullTotalPageFile / 1_048_576,
    ))
}

/// 只修剪当前进程，不触碰终端子进程。
pub(crate) fn trim() -> bool {
    // SAFETY: this pseudo handle always refers to the current process, never a PTY child.
    unsafe { K32EmptyWorkingSet(GetCurrentProcess()) != 0 }
}

pub(crate) struct Graphics {
    handle: PDH_HQUERY,
    counters: [PDH_HCOUNTER; 2],
    adapters: Option<Vec<(String, u64)>>,
}

// SAFETY: PDH handles are not thread-affine. Only the owning, sequential sampler
// accesses this query and its counters. No pointers into a result buffer escape.
unsafe impl Send for Graphics {}

impl Drop for Graphics {
    fn drop(&mut self) {
        // SAFETY: a successful OpenQuery transfers ownership of all counters to us.
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}

impl Graphics {
    pub(crate) fn new() -> Option<Self> {
        Self::open([
            r"\GPU Engine(*)\Utilization Percentage",
            r"\GPU Adapter Memory(*)\Dedicated Usage",
        ])
        .map(|mut graphics| {
            // Capacity is fixed; read it once each time sampling starts.
            graphics.adapters = adapter_capacities();
            graphics
        })
    }
    fn open(paths: [&str; 2]) -> Option<Self> {
        let mut handle = null_mut();
        // SAFETY: null data source selects local real-time counters.
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            return None;
        }
        let counters = paths.map(|path| {
            let mut counter = null_mut();
            let name: Vec<_> = path.encode_utf16().chain([0]).collect();
            // SAFETY: name is terminated and valid through the call.
            if unsafe { PdhAddEnglishCounterW(handle, name.as_ptr(), 0, &mut counter) } == 0 {
                counter
            } else {
                null_mut()
            }
        });
        Some(Self {
            handle,
            counters,
            adapters: None,
        })
    }
    pub(crate) fn sample_graphics(&mut self, stats: &mut Stats) {
        // SAFETY: owned query, never sampled concurrently.
        if unsafe { PdhCollectQueryData(self.handle) } != 0 {
            return;
        }
        if let Some(total) = with_items(self.counters[0], PDH_FMT_DOUBLE, |items| {
            engine_usage(items.iter().filter_map(|item| {
                let value = &item.FmtValue;
                if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
                    return None;
                }
                // SAFETY: PDH_FMT_DOUBLE was requested and the sample is valid.
                Some(unsafe { value.Anonymous.doubleValue })
            }))
        }) {
            stats.gpu = total;
        }
        (stats.vram, stats.vram_total) = with_items(self.counters[1], PDH_FMT_LARGE, |items| {
            let total = self.adapters.as_ref().and_then(|adapters| {
                let names: Option<Vec<_>> = items
                    .iter()
                    // SAFETY: names are terminated and live in the buffer behind `items`.
                    .map(|item| unsafe { windows_core::PCWSTR(item.szName).to_string() }.ok())
                    .map(|name| name.map(|name| name.to_ascii_lowercase()))
                    .collect();
                capacity_of(adapters, &names?)
            });
            (sum_bytes(items), total)
        })
        .unwrap_or_default();
    }
}

fn bytes(value: &PDH_FMT_COUNTERVALUE) -> Option<u64> {
    if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    // SAFETY: the caller requested PDH_FMT_LARGE and checked the status.
    u64::try_from(unsafe { value.Anonymous.largeValue }).ok()
}

fn engine_usage(samples: impl Iterator<Item = f64>) -> Option<u64> {
    samples
        .filter(|n| n.is_finite() && *n >= 0.)
        .reduce(|total, n| total + n)
        .map(|total| total.round().min(100.) as u64)
}

fn sum_bytes(items: &[PDH_FMT_COUNTERVALUE_ITEM_W]) -> Option<u64> {
    let mut values = items.iter().map(|item| bytes(&item.FmtValue));
    // Missing instances are unavailable, not a measured zero. Sum all adapters.
    let first = values.next()??;
    values.try_fold(first, |sum, value| sum.checked_add(value?))
}

fn with_items<T>(
    counter: PDH_HCOUNTER,
    format: u32,
    read: impl FnOnce(&[PDH_FMT_COUNTERVALUE_ITEM_W]) -> T,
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
    Some(read(items.get(..count as usize)?))
}

#[test]
fn gpu_utilization_sums_valid_engines_and_caps_the_total() {
    assert_eq!(engine_usage([80., 24.25, f64::NAN].into_iter()), Some(100));
    assert_eq!(engine_usage([55.4, 0.].into_iter()), Some(55));
    assert_eq!(engine_usage([0.].into_iter()), Some(0));
    assert_eq!(engine_usage([-1.].into_iter()), None);
}

#[test]
fn video_memory_sums_adapters_and_rejects_invalid_samples() {
    let mut rows = [PDH_FMT_COUNTERVALUE_ITEM_W::default(); 2];
    for (row, value) in rows.iter_mut().zip([10, 20]) {
        row.FmtValue.CStatus = PDH_CSTATUS_VALID_DATA;
        row.FmtValue.Anonymous.largeValue = value;
    }
    assert_eq!(sum_bytes(&rows), Some(30));
    assert_eq!(sum_bytes(&[]), None);
    rows[1].FmtValue.CStatus = PDH_CSTATUS_INVALID_DATA;
    assert_eq!(sum_bytes(&rows), None);
}

#[test]
fn video_memory_total_ignores_virtual_display_duplicates() {
    let adapters = [
        ("luid_a_", 11),
        ("luid_b_", 11),
        ("luid_c_", 11),
        ("luid_d_", 0),
    ]
    .map(|(luid, size)| (luid.to_string(), size));
    let total = |names: &[&str]| {
        let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
        capacity_of(&adapters, &names)
    };
    // b and c are virtual-display copies of a, absent from the usage counter.
    assert_eq!(total(&["luid_a_phys_0", "luid_d_phys_0"]), Some(11));
    // Two real cards of the same model both count; two nodes of one card do not.
    assert_eq!(total(&["luid_a_phys_0", "luid_b_phys_0"]), Some(22));
    assert_eq!(total(&["luid_a_phys_0", "luid_a_phys_1"]), Some(11));
    assert_eq!(total(&["luid_a_phys_0", "luid_x_phys_0"]), None);
    assert_eq!(total(&["luid_d_phys_0"]), None);
}

mod presentation;
pub(crate) use presentation::{windows_file_display_name, windows_file_icon_bmp};

pub(crate) struct Memory(Graphics);

impl Memory {
    pub(crate) fn new() -> Option<Self> {
        Graphics::open([
            r"\Memory\Cache Bytes",
            r"\Memory\Free & Zero Page List Bytes",
        ])
        .map(Self)
    }

    pub(crate) fn sample(&mut self) -> Option<[u64; 2]> {
        // SAFETY: the sequential sampler owns the query and both counters.
        if unsafe { PdhCollectQueryData(self.0.handle) } != 0 {
            return None;
        }
        let [cached, free] = self.0.counters.map(|counter| {
            let mut value = PDH_FMT_COUNTERVALUE::default();
            // SAFETY: value is writable and bytes() checks the sample status.
            if counter.is_null()
                || unsafe {
                    PdhGetFormattedCounterValue(counter, PDH_FMT_LARGE, null_mut(), &mut value)
                } != 0
            {
                return None;
            }
            bytes(&value)
        });
        Some([cached?, free?])
    }
}
