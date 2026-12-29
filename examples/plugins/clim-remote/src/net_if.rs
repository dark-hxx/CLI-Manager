//! Local network interface enumeration without extra crate dependencies.
//!
//! Returns active interface IP addresses sorted with private LAN IPv4 first,
//! public/other IPv4 next, non-loopback IPv6 next, and `127.0.0.1` last.
use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAddr {
    /// Host-safe `Control::Choice` option key (`[a-zA-Z0-9._-]`, no colons).
    pub choice_key: String,
    pub ip: IpAddr,
    /// Display string for the IP (`192.168.1.20` or `[fe80::1]`).
    pub label: String,
    /// Human-readable interface/category note.
    pub detail: String,
}

fn is_private_lan_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

fn sort_rank(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if is_private_lan_v4(v4) => 0,
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() => 1,
        IpAddr::V4(v4) if v4.is_link_local() => 2,
        IpAddr::V6(v6) if !v6.is_loopback() && !v6.is_unspecified() => 3,
        IpAddr::V4(v4) if v4.is_loopback() => 4,
        _ => 5,
    }
}

fn classify(ip: IpAddr, iface: &str, zh: bool) -> String {
    let kind = match ip {
        IpAddr::V4(v4) if v4.is_loopback() => {
            if zh {
                "本机回环"
            } else {
                "Loopback"
            }
        }
        IpAddr::V4(v4) if is_private_lan_v4(v4) => {
            if zh {
                "局域网"
            } else {
                "LAN"
            }
        }
        IpAddr::V4(v4) if v4.is_link_local() => {
            if zh {
                "链路本地"
            } else {
                "Link-local"
            }
        }
        IpAddr::V4(_) => "IPv4",
        IpAddr::V6(v6) if v6.is_loopback() => {
            if zh {
                "本机回环"
            } else {
                "Loopback"
            }
        }
        IpAddr::V6(v6) if v6.is_unicast_link_local() => "IPv6 LL",
        IpAddr::V6(_) => "IPv6",
    };
    let clean: String = iface.chars().filter(|c| !c.is_control()).take(36).collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        kind.to_owned()
    } else {
        format!("{trimmed} · {kind}")
    }
}

pub fn format_ip_label(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

pub fn enumerate_local_ips(zh: bool) -> Vec<LocalAddr> {
    let mut raw = platform_enumerate();
    let mut seen = HashSet::new();
    raw.retain(|(ip, _)| {
        if ip.is_unspecified() {
            return false;
        }
        if let IpAddr::V4(v4) = ip
            && v4.octets() == [0, 0, 0, 0]
        {
            return false;
        }
        seen.insert(*ip)
    });
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    if seen.insert(loopback) {
        raw.push((loopback, String::new()));
    }
    raw.sort_by(|(a, na), (b, nb)| {
        sort_rank(*a)
            .cmp(&sort_rank(*b))
            .then_with(|| a.to_string().cmp(&b.to_string()))
            .then_with(|| na.cmp(nb))
    });
    raw.into_iter()
        .enumerate()
        .map(|(i, (ip, iface))| LocalAddr {
            choice_key: format!("ip_{i}"),
            label: format_ip_label(ip),
            detail: classify(ip, &iface, zh),
            ip,
        })
        .collect()
}

pub fn default_bind_ip() -> IpAddr {
    enumerate_local_ips(false)
        .into_iter()
        .find(|a| matches!(a.ip, IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local()))
        .map(|a| a.ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

#[cfg(windows)]
fn platform_enumerate() -> Vec<(IpAddr, String)> {
    use std::net::Ipv6Addr;
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS},
        NetworkManagement::IpHelper::{
            GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
            GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        },
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6},
    };

    const IF_OPER_STATUS_UP: i32 = 1;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u8> = vec![0u8; size as usize];

    for _ in 0..3 {
        let ret = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                &mut size,
            )
        };
        if ret == ERROR_BUFFER_OVERFLOW {
            buf.resize(size as usize, 0);
            continue;
        }
        if ret != ERROR_SUCCESS {
            return Vec::new();
        }
        break;
    }

    let mut out = Vec::new();
    let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !cur.is_null() {
        let adapter = unsafe { &*cur };
        if adapter.OperStatus == IF_OPER_STATUS_UP {
            let name = if adapter.FriendlyName.is_null() {
                String::new()
            } else {
                unsafe {
                    let mut len = 0usize;
                    while *adapter.FriendlyName.add(len) != 0 && len < 128 {
                        len += 1;
                    }
                    String::from_utf16_lossy(std::slice::from_raw_parts(adapter.FriendlyName, len))
                }
            };
            let mut ua = adapter.FirstUnicastAddress;
            while !ua.is_null() {
                let addr = unsafe { &*ua };
                let sa = addr.Address.lpSockaddr;
                if !sa.is_null() {
                    let family = unsafe { (*sa).sa_family };
                    if family == AF_INET {
                        let sin = unsafe { &*sa.cast::<SOCKADDR_IN>() };
                        let octets = unsafe { sin.sin_addr.S_un.S_addr.to_ne_bytes() };
                        let ip = IpAddr::V4(Ipv4Addr::from(octets));
                        out.push((ip, name.clone()));
                    } else if family == AF_INET6 {
                        let sin6 = unsafe { &*sa.cast::<SOCKADDR_IN6>() };
                        let octets = unsafe { sin6.sin6_addr.u.Byte };
                        let ip = IpAddr::V6(Ipv6Addr::from(octets));
                        out.push((ip, name.clone()));
                    }
                }
                ua = addr.Next;
            }
        }
        cur = adapter.Next;
    }
    out
}

#[cfg(unix)]
fn platform_enumerate() -> Vec<(IpAddr, String)> {
    use std::{ffi::CStr, net::Ipv6Addr};
    let mut out = Vec::new();
    let mut ifaddrs: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ifaddrs) } != 0 {
        return out;
    }
    let mut cur = ifaddrs;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        let up = (ifa.ifa_flags as i32 & libc::IFF_UP) != 0;
        if up && !ifa.ifa_addr.is_null() {
            let name = if ifa.ifa_name.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned() }
            };
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            if family == libc::AF_INET {
                let sin = unsafe { &*ifa.ifa_addr.cast::<libc::sockaddr_in>() };
                let ip = IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                out.push((ip, name));
            } else if family == libc::AF_INET6 {
                let sin6 = unsafe { &*ifa.ifa_addr.cast::<libc::sockaddr_in6>() };
                let ip = IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr));
                out.push((ip, name));
            }
        }
        cur = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(ifaddrs) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerates_loopback_and_safe_choice_keys() {
        let addrs = enumerate_local_ips(true);
        assert!(
            addrs
                .iter()
                .any(|a| a.ip == IpAddr::V4(Ipv4Addr::LOCALHOST)),
            "must always include 127.0.0.1"
        );
        for a in &addrs {
            assert!(
                !a.choice_key.is_empty()
                    && a.choice_key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            );
            assert!(!a.label.is_empty());
        }
    }
}
