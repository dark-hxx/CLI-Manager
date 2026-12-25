//! Connect once, prove the peer of this exact socket before writing even the
//! device token, and never follow redirects, retry a POST or use a proxy.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE},
    NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_CONNECTIONS},
    Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
};
use zeroize::Zeroizing;

const UNTRUSTED: &str = "仅允许连接当前用户已核验的本机 Core / Verified local Core required";
const BAD: &str = "内核认证或响应异常 / Invalid Core response";
const TIMEOUT: Duration = Duration::from_secs(3);

fn address(base: &str) -> Result<SocketAddrV4> {
    let addr = base
        .strip_prefix("http://")
        .and_then(|s| s.parse::<SocketAddrV4>().ok())
        .context(UNTRUSTED)?;
    ensure!(
        *addr.ip() == Ipv4Addr::LOCALHOST && addr.port() > 0,
        UNTRUSTED
    );
    Ok(addr)
}

pub(super) fn connect(base: &str, root: &Path) -> Result<BufReader<TcpStream>> {
    let addr = address(base)?;
    let socket = TcpStream::connect_timeout(&addr.into(), TIMEOUT)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let pid = peer(&snapshot()?, addr.port(), socket.local_addr()?.port()).context(UNTRUSTED)?;
    let record_path = root.join("data/server.pid");
    let expected = crate::platform::component::verify_profile_root(root)
        .map_err(|_| anyhow::anyhow!(UNTRUSTED))?;
    ensure!(
        record_path.symlink_metadata()?.is_file() && expected.symlink_metadata()?.is_file(),
        UNTRUSTED
    );
    let mut record = vec![];
    File::open(record_path)?
        .take(8193)
        .read_to_end(&mut record)?;
    ensure!(record.len() <= 8192, UNTRUSTED);
    let recorded: Value =
        serde_json::from_slice(&record).map_err(|_| anyhow::anyhow!(UNTRUSTED))?;
    let image = expected.canonicalize()?;
    let reported = Path::new(recorded["exe"].as_str().context(UNTRUSTED)?);
    ensure!(
        recorded["pid"] == pid
            && image == process_image(pid).context(UNTRUSTED)?.canonicalize()?
            && image == root.canonicalize()?.join(expected.strip_prefix(root)?)
            && (reported == image
                || reported == expected
                || (reported == root.join("current/tap-code-server.exe")
                    && reported.canonicalize()? == image)),
        UNTRUSTED
    );
    let mut file = File::options().read(true).share_mode(1).open(&image)?;
    ensure!(file.metadata()?.len() <= 128 << 20, UNTRUSTED);
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    ensure!(
        format!("{:x}", sha.finalize()) == crate::platform::component::IMAGE,
        UNTRUSTED
    );
    Ok(BufReader::new(socket))
}

fn snapshot() -> Result<Vec<u32>> {
    let mut table = vec![0u32; 4096];
    for _ in 0..4 {
        let mut size = (table.len() * 4) as u32;
        // SAFETY: the DWORD-aligned output buffer covers size bytes. AF_INET
        // selects the six-DWORD MIB_TCPROW_OWNER_PID layout consumed below.
        let rc = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut size,
                0,
                2,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if rc == 0 {
            return Ok(table);
        }
        ensure!(
            rc == ERROR_INSUFFICIENT_BUFFER && size <= 4_194_304,
            UNTRUSTED
        );
        table.resize((size as usize).div_ceil(4), 0);
    }
    anyhow::bail!(UNTRUSTED)
}

fn peer(table: &[u32], server: u16, client: u16) -> Option<u32> {
    let (&count, rows) = table.split_first()?;
    let local = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    let mut matching = rows
        .as_chunks::<6>()
        .0
        .get(..count as usize)?
        .iter()
        .filter(|row| {
            row[0] == 5
                && row[1] == local
                && row[3] == local
                && u16::from_be(row[2] as u16) == server
                && u16::from_be(row[4] as u16) == client
        });
    let pid = matching.next()?[5];
    (pid != 0 && matching.next().is_none()).then_some(pid)
}

fn user(process: HANDLE) -> Option<Box<[usize; 32]>> {
    let mut data = Box::new([0usize; 32]);
    let mut token = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: the aligned allocation containing TOKEN_USER also owns its SID.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let _guard = OwnedHandle::from_raw_handle(token);
        if GetTokenInformation(
            token,
            TokenUser,
            data.as_mut_ptr().cast(),
            size_of_val(&*data) as u32,
            &mut size,
        ) == 0
        {
            return None;
        }
    }
    Some(data)
}

fn process_image(pid: u32) -> Option<PathBuf> {
    // SAFETY: keep both user buffers and the query handle alive for all calls.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let _guard = OwnedHandle::from_raw_handle(process);
        let target = user(process)?;
        let me = user(GetCurrentProcess())?;
        if EqualSid(
            (*target.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*me.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
        {
            return None;
        }
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        Some(OsString::from_wide(&path[..len as usize]).into())
    }
}

pub(super) fn request(
    socket: &mut BufReader<TcpStream>,
    token: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Value> {
    ensure!(
        (1..=4096).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic()),
        BAD
    );
    let target = socket.get_ref().peer_addr()?;
    let method = if body.is_some() { "POST" } else { "GET" };
    let payload = body.unwrap_or_default();
    let head = Zeroizing::new(format!(
        "{method} {path} HTTP/1.1\r\nHost: {target}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        payload.len()
    ));
    socket.get_mut().write_all(head.as_bytes())?;
    socket.get_mut().write_all(payload)?;
    // Core 656 sends fixed-size JSON responses. Reject ambiguous framing before reuse.
    let mut header = String::new();
    let mut length = None;
    let mut remaining = 16384;
    loop {
        let first = remaining == 16384;
        header.clear();
        let size = socket.by_ref().take(remaining).read_line(&mut header)?;
        ensure!(size > 0 && header.ends_with("\r\n"), BAD);
        remaining -= size as u64;
        if first {
            ensure!(header.starts_with("HTTP/1.1 2"), BAD);
        } else if header == "\r\n" {
            break;
        } else {
            let (key, value) = header.split_once(':').context(BAD)?;
            ensure!(!key.eq_ignore_ascii_case("transfer-encoding"), BAD);
            if key.eq_ignore_ascii_case("content-length") {
                ensure!(length.is_none(), BAD);
                length = Some(value.trim().parse::<usize>().context(BAD)?);
            }
        }
    }
    let size = length.filter(|n| *n <= 2_097_152).context(BAD)?;
    let mut bytes = Zeroizing::new(vec![0; size]);
    socket.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(BAD))
}

#[test]
fn requires_exact_connected_owner_and_loopback() {
    for addr in [
        "http://localhost:99",
        "http://127.0.0.1:0",
        "https://127.0.0.1:90",
        "http://192.168.0.1:80",
        "http://127.0.0.1:90/",
    ] {
        assert!(address(addr).is_err());
    }
    let ip = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    let rows = [
        1,
        5,
        ip,
        42u16.to_be() as u32,
        ip,
        84u16.to_be() as u32,
        410,
    ];
    assert_eq!(peer(&rows, 42, 84), Some(410));
    assert_eq!(peer(&rows, 84, 42), None);
    assert_eq!(peer(&rows[..6], 42, 84), None);
}
