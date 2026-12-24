use std::net::Ipv4Addr;
use windows_sys::Win32::{
    Foundation::ERROR_BUFFER_OVERFLOW,
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, IpDadStatePreferred, SOCKADDR_IN},
};

fn supported(address: Ipv4Addr, name: &str, description: &str) -> bool {
    // Shared 100.64/10 is not necessarily a tailnet. Do not treat ISP CGNAT as a private adapter.
    address.is_private()
        || (super::tailnet(address)
            && [name, description]
                .iter()
                .any(|s| s.to_ascii_lowercase().contains("tailscale")))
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
                    if supported(ip, &name, &desc) && !result.iter().any(|(old, _)| old == &ip) {
                        result.push((ip, crate::clean(name.trim(), 62)));
                    }
                }
            }
            result.sort_by_key(|(ip, _)| super::tailnet(*ip));
            return result;
        }
    }
    Vec::new()
}

#[test]
fn only_private_or_identified_tailscale_networks() {
    let allowed = |addr: &str, name: &str| supported(addr.parse().unwrap(), name, "");
    assert!(allowed("192.168.1.20", "Wi-Fi"));
    assert!(allowed("100.64.1.2", "Tailscale"));
    assert!(!allowed("100.64.1.2", "Ethernet"));
    for addr in [
        "0.0.0.0",
        "100.128.1.2",
        "127.0.0.1",
        "169.254.23.11",
        "8.8.8.8",
    ] {
        assert!(!allowed(addr, "Tailscale"));
    }
}
