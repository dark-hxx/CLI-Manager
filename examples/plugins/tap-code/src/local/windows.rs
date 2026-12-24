use super::{Client, LocalCore, Result};
use anyhow::{Context, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    net::Ipv4Addr,
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE},
    NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER},
    Networking::WinSock::AF_INET,
    Security::{
        EqualSid, GetTokenInformation, TOKEN_IMPERSONATE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{Com::CoTaskMemFree, Threading::*},
    UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
};

const SERVER: &str = "tap-code-server.exe";
// Tested Windows x64 binary (pre-0.0.4, Core 656). Unknown builds stay manual.
const TESTED_SHA256: &[&str] =
    &["c1a83a933f39f16b0438f51d18123911983a1de12efa00cdb15a534403bfcc01"];

#[derive(PartialEq)]
pub(super) struct Instance {
    root: PathBuf,
    image: PathBuf,
    pid: u32,
    created: u64,
}

#[derive(Deserialize)]
struct Record {
    pid: u32,
    exe: PathBuf,
}

// The host deliberately redirects plugin home variables. Do not follow an
// inherited environment variable, PATH lookup, .cmd shim or PowerShell script.
pub fn discover() -> Option<LocalCore> {
    let mut path = null_mut();
    // SAFETY: on success Shell returns a NUL-terminated COM allocation.
    let mut root = unsafe {
        // An explicit current-user token lets Shell resolve the registered folder
        // without expanding the sandboxed USERPROFILE in the plugin environment.
        let mut token = null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_IMPERSONATE,
            &mut token,
        ) == 0
        {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let hr = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, token.as_raw_handle(), &mut path);
        if path.is_null() {
            return None;
        }
        let value = (hr >= 0).then(|| {
            let len = (0..).take_while(|&i| *path.add(i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)))
        });
        CoTaskMemFree(path.cast());
        value?
    };
    root.push("tap-code");
    discover_at(&root)
}

fn discover_at(root: &Path) -> Option<LocalCore> {
    let data = root.join("data");
    let pid_path = data.join("server.pid");
    if !root.symlink_metadata().ok()?.is_dir()
        || !root
            .join(".tap-code-managed")
            .symlink_metadata()
            .ok()?
            .is_file()
        || !data.symlink_metadata().ok()?.is_dir()
        || !pid_path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(pid_path)
        .ok()?
        .take(8193)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 8192 {
        return None;
    }
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    let (exe, created) = process_image(record.pid)?;
    let image = managed_image(root, &exe)?;
    if managed_image(root, &record.exe)? != image {
        return None;
    }
    let (ip, port) = listener(record.pid)?;
    Some(LocalCore {
        base: format!("http://{ip}:{port}"),
        instance: Instance {
            root: root.into(),
            image,
            pid: record.pid,
            created,
        },
    })
}

fn managed_image(root: &Path, path: &Path) -> Option<PathBuf> {
    // current can be a junction to releases/<version>. Check both sides.
    fn matches(root: &Path, path: &Path) -> bool {
        let Some(dir) = path.parent() else {
            return false;
        };
        path.file_name().is_some_and(|s| s == SERVER)
            && (dir == root.join("current")
                || dir.parent() == Some(root.join("releases").as_path()))
    }
    if !matches(root, path) || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let image = path.canonicalize().ok()?;
    matches(&root.canonicalize().ok()?, &image).then_some(image)
}

fn process_image(pid: u32) -> Option<(PathBuf, u64)> {
    // SAFETY: own each successful OpenProcess handle for all queries.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let _process = OwnedHandle::from_raw_handle(handle);
        let user = token_user(handle)?;
        let me = token_user(GetCurrentProcess())?;
        if EqualSid(
            (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*me.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
        {
            return None;
        }
        let mut name = vec![0u16; 32768];
        let mut len = name.len() as u32;
        let [mut created, mut exit, mut kernel, mut time] = [FILETIME::default(); 4];
        if QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut len) == 0
            || GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut time) == 0
        {
            return None;
        }
        let image = OsString::from_wide(&name[..len as usize]);
        let stamp = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        Some((image.into(), stamp))
    }
}

fn token_user(process: HANDLE) -> Option<Box<[usize; 32]>> {
    // TOKEN_USER contains a pointer into this same, pointer-aligned allocation.
    let mut user = Box::new([0usize; 32]);
    let mut token = null_mut();
    let mut bytes = 0;
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let ok = GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&*user) as u32,
            &mut bytes,
        );
        (ok != 0).then_some(user)
    }
}

fn listener(pid: u32) -> Option<(Ipv4Addr, u16)> {
    // Snapshot actual sockets; no probing of ports or reading server.env.
    let mut table = vec![0u32; 1024];
    for _ in 0..3 {
        let mut size = size_of_val(&*table) as u32;
        let status = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        match status {
            0 => return unique_loopback(pid, &table),
            ERROR_INSUFFICIENT_BUFFER if (4..=4_194_304).contains(&size) => {
                table.resize((size as usize).div_ceil(4), 0);
            }
            _ => return None,
        }
    }
    None
}

fn unique_loopback(pid: u32, table: &[u32]) -> Option<(Ipv4Addr, u16)> {
    // MIB_TCPTABLE_OWNER_PID: DWORD count, then six DWORDs per IPv4 row.
    let (&count, data) = table.split_first()?;
    let rows = data
        .get(..(count as usize).checked_mul(6)?)?
        .as_chunks::<6>()
        .0
        .iter();
    let mut owned = rows.filter(|row| row[5] == pid);
    let row = owned.next()?;
    let ip = Ipv4Addr::from(row[1].to_ne_bytes());
    let port = u16::from_be(row[2] as u16);
    (ip.is_loopback() && port != 0 && owned.next().is_none()).then_some((ip, port))
}

fn tested_image(image: &Path) -> Option<File> {
    // Keep this read-only share open through launch; block writes/deletion.
    let mut file = File::options().read(true).share_mode(1).open(image).ok()?;
    if file.metadata().ok()?.len() > 128 << 20 {
        return None;
    }
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha).ok()?;
    let digest = format!("{:x}", sha.finalize());
    TESTED_SHA256.contains(&digest.as_str()).then_some(file)
}

impl LocalCore {
    pub fn can_authorize(&self) -> bool {
        tested_image(&self.instance.image).is_some()
    }

    fn check_running(&self) -> Result<()> {
        ensure!(
            discover_at(&self.instance.root).as_ref() == Some(self),
            "本机 Core 已变化，请重新检测"
        );
        Ok(())
    }

    pub fn connect(&self) -> Result<Client> {
        let instance = &self.instance;
        let _verified = tested_image(&instance.image).context("此版本请使用设备令牌连接")?;
        self.check_running()?;
        let mut child = Command::new(&instance.image)
            .current_dir(&instance.root)
            .env_clear()
            .env(
                "SystemRoot",
                std::env::var_os("SystemRoot").context("缺少系统目录")?,
            )
            .arg("--data-dir")
            .arg(instance.root.join("data"))
            .args([
                "token", "create", "--label", "FarDock", "--days", "7", "--plain",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动本机授权，请使用设备令牌连接")?;
        let deadline = Instant::now() + Duration::from_millis(1700);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(status.success(), "本机授权失败，请使用设备令牌连接");
                    break;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("本机授权未完成，请在 Core 检查 FarDock 设备");
                }
            }
        }
        let mut output = String::new();
        child
            .stdout
            .context("未收到授权结果")?
            .take(1025)
            .read_to_string(&mut output)
            .context("无法读取授权结果")?;
        ensure!(output.len() <= 1024, "本机授权结果异常");
        self.check_running()?;
        Client::login(self.base.clone(), output.trim().into())
    }
}

#[cfg(test)]
mod tests;
