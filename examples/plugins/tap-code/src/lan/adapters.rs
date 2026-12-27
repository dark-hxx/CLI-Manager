use std::net::Ipv4Addr;
use windows_sys::Win32::{
    Foundation::ERROR_BUFFER_OVERFLOW,
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, IpDadStatePreferred, SOCKADDR_IN},
};

// 100.64/10 also occurs on physical ISP interfaces. Accept that range only
// on a recognized overlay; the tunnel name alone (e.g. "wt0") is not proof.
fn candidate_label(ip: Ipv4Addr, name: &str, description: &str, if_type: u32) -> Option<String> {
    let name = name.trim();
    let desc = description.trim();
    let has = |brand: &str| {
        [name, desc]
            .iter()
            .any(|s| s.to_ascii_lowercase().contains(brand))
    };
    let overlay = if has("tailscale") {
        Some("Tailscale")
    } else if has("netbird") {
        Some("NetBird")
    } else if matches!(if_type, IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL)
        && ["WireGuard Tunnel", "Wintun Userspace Tunnel"]
            .iter()
            .any(|d| desc.eq_ignore_ascii_case(d))
    {
        // NetBird defaults to wt0 but also allows renaming. Windows reports
        // the driver, not the owner: don't mislabel other WireGuard tunnels.
        Some("WireGuard")
    } else {
        None
    };
    if !ip.is_private() && !(super::shared_range(ip) && overlay.is_some()) {
        return None;
    }
    let name = if name.is_empty() { desc } else { name };
    let label = match overlay {
        Some(kind)
            if !name
                .to_ascii_lowercase()
                .contains(&kind.to_ascii_lowercase()) =>
        {
            format!("{kind} · {name}")
        }
        _ => name.to_owned(),
    };
    Some(crate::clean(&label, 78))
}

pub fn interfaces() -> Vec<(Ipv4Addr, String)> {
    let mut bytes = 15 * 1024u32;
    let flags = GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_DNS_SERVER;
    for _ in 0..3 {
        if !(1..=4_194_304).contains(&bytes) {
            break;
        }
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
        let head = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: buffer is 8-byte aligned and sized for bytes; all pointers used
        // below are returned by Windows and consumed before dropping the buffer.
        unsafe {
            match GetAdaptersAddresses(AF_INET.into(), flags, std::ptr::null(), head, &mut bytes) {
                ERROR_BUFFER_OVERFLOW => continue,
                0 => (),
                _ => break,
            }
            let mut result = Vec::new();
            let mut next = head;
            while let Some(adapter) = next.as_ref() {
                next = adapter.Next;
                if adapter.OperStatus != IfOperStatusUp
                    || adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK
                {
                    continue;
                }
                let read = |s: *const u16| {
                    if s.is_null() {
                        return String::new();
                    }
                    let len = (0..256).take_while(|i| *s.add(*i) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(s, len))
                };
                let name = read(adapter.FriendlyName);
                let desc = read(adapter.Description);
                let mut cursor = adapter.FirstUnicastAddress;
                while let Some(row) = cursor.as_ref() {
                    cursor = row.Next;
                    if row.DadState != IpDadStatePreferred
                        || row.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32
                    {
                        continue;
                    }
                    let Some(socket) = row.Address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref() else {
                        continue;
                    };
                    if socket.sin_family != AF_INET {
                        continue;
                    }
                    let ip = Ipv4Addr::from(socket.sin_addr.S_un.S_addr.to_ne_bytes());
                    if let Some(label) = candidate_label(ip, &name, &desc, adapter.IfType)
                        && !result.iter().any(|(old, _)| old == &ip)
                    {
                        result.push((ip, label));
                    }
                }
            }
            result.sort_by_key(|(ip, _)| super::shared_range(*ip));
            return result;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_range_requires_a_recognized_overlay_and_keeps_its_identity() {
        let ip = Ipv4Addr::new(100, 95, 1, 2);
        for (name, desc, kind, expected) in [
            (
                "wt0",
                "WireGuard Tunnel",
                IF_TYPE_PROP_VIRTUAL,
                Some("WireGuard · wt0"),
            ),
            (
                "office",
                "Wintun Userspace Tunnel",
                IF_TYPE_TUNNEL,
                Some("WireGuard · office"),
            ),
            (
                "NetBird",
                "WireGuard Tunnel",
                IF_TYPE_PROP_VIRTUAL,
                Some("NetBird"),
            ),
            (
                "vpn",
                "Tailscale Tunnel",
                IF_TYPE_PROP_VIRTUAL,
                Some("Tailscale · vpn"),
            ),
            ("Tailscale", "", IF_TYPE_PROP_VIRTUAL, Some("Tailscale")),
            ("wt0", "Ethernet", IF_TYPE_ETHERNET_CSMACD, None),
            (
                "ethernet",
                "WireGuard Tunnel",
                IF_TYPE_ETHERNET_CSMACD,
                None,
            ),
            ("unknown", "Tunnel", IF_TYPE_TUNNEL, None),
        ] {
            assert_eq!(candidate_label(ip, name, desc, kind).as_deref(), expected);
        }
        assert_eq!(
            candidate_label(
                "192.168.1.20".parse().unwrap(),
                "Wi-Fi",
                "",
                IF_TYPE_IEEE80211
            )
            .as_deref(),
            Some("Wi-Fi")
        );
        for addr in [
            "0.0.0.0",
            "100.128.1.2",
            "127.0.0.1",
            "169.254.23.11",
            "8.8.8.8",
        ] {
            assert!(
                candidate_label(
                    addr.parse().unwrap(),
                    "wt0",
                    "WireGuard Tunnel",
                    IF_TYPE_PROP_VIRTUAL
                )
                .is_none()
            );
        }
    }

    #[test]
    #[ignore = "requires a local, active overlay adapter; enumeration only"]
    fn real_overlay_candidate() {
        let ip: Ipv4Addr = std::env::var("TAP_CODE_TEST_OVERLAY_IP")
            .unwrap()
            .parse()
            .unwrap();
        let label = std::env::var("TAP_CODE_TEST_OVERLAY_LABEL").unwrap();
        assert!(
            interfaces()
                .iter()
                .any(|(found, name)| *found == ip && name == &label)
        );
    }
}
