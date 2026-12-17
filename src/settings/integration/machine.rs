use super::Machine;
use std::{net::Ipv4Addr, ptr::null_mut};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{GetIpAddrTable, MIB_IPADDRROW_XP},
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        SystemInformation::{
            GetLogicalProcessorInformation, GetTickCount64, RelationProcessorCore,
            SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
        },
    },
};

fn local_address() -> Option<String> {
    let mut buffer = [0u32; 4096];
    let mut size = size_of_val(&buffer) as u32;
    if unsafe { GetIpAddrTable(buffer.as_mut_ptr().cast(), &mut size, 0) } != 0 {
        return None;
    }
    buffer[1..]
        .as_chunks::<{ size_of::<MIB_IPADDRROW_XP>() / size_of::<u32>() }>()
        .0
        .iter()
        .take(buffer[0] as usize)
        .map(|row| Ipv4Addr::from(row[0].to_ne_bytes()))
        .filter(|address| {
            !address.is_loopback() && !address.is_unspecified() && !address.is_link_local()
        })
        .min_by_key(|address| !address.is_private())
        .map(|address| address.to_string())
}

fn processors() -> Option<(usize, u32)> {
    let mut size = 0;
    unsafe { GetLogicalProcessorInformation(null_mut(), &mut size) };
    if size == 0 || size > 1_048_576 {
        return None;
    }
    let stride = size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let mut entries =
        vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); (size as usize).div_ceil(stride)];
    if unsafe { GetLogicalProcessorInformation(entries.as_mut_ptr(), &mut size) } == 0 {
        return None;
    }
    let cores = entries
        .iter()
        .take(size as usize / stride)
        .filter(|entry| entry.Relationship == RelationProcessorCore);
    let threads = cores
        .clone()
        .map(|entry| entry.ProcessorMask.count_ones())
        .sum();
    (threads > 0).then(|| (cores.count(), threads))
}

fn disk() -> Option<(String, u64, u64)> {
    let drive = std::env::var("SystemDrive").ok()?;
    if drive.len() != 2 || !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(':') {
        return None;
    }
    let root: Vec<_> = format!("{drive}\\\0").encode_utf16().collect();
    let (mut total, mut free) = (0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) };
    (ok != 0 && total > 0 && total >= free).then_some((drive, total - free, total))
}

fn version(name: &str) -> Option<String> {
    let path: Vec<_> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
        .encode_utf16()
        .collect();
    let key: Vec<_> = name.encode_utf16().chain([0]).collect();
    let mut value = [0u16; 128];
    let mut bytes = size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            key.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == 0).then(|| {
        String::from_utf16_lossy(&value)
            .trim_end_matches('\0')
            .to_string()
    })
}

impl Machine {
    pub(super) fn collect() -> Self {
        let mut os = version("ProductName").unwrap_or_else(|| "Windows".into());
        if version("CurrentBuildNumber")
            .and_then(|build| build.parse::<u32>().ok())
            .is_some_and(|build| build >= 22000)
        {
            os = os.replacen("Windows 10", "Windows 11", 1);
        }
        Self {
            host: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "—".into()),
            os,
            ip: local_address(),
            processors: processors(),
            uptime: unsafe { GetTickCount64() } / 1000,
            disk: disk(),
        }
    }
}

#[test]
fn machine_snapshot_has_consistent_capacity_and_core_counts() {
    let snapshot = Machine::collect();
    assert!(
        snapshot
            .disk
            .is_some_and(|(_, used, total)| used <= total && total > 0)
    );
    assert!(
        snapshot
            .processors
            .is_some_and(|(cores, threads)| cores > 0 && cores <= threads as usize)
    );
}
