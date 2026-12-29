//! Local current-user-only admin IPC channel for `clim-remote --agent`.
//!
//! - Unix: `<data-dir>/admin.sock` (mode `0600`, dir `0700`)
//! - Windows: `\\.\pipe\clim-remote-admin-<sha256(canonical_data_dir)[..16]>`
//!   with current-user SID DACL and `PIPE_REJECT_REMOTE_CLIENTS`.
#![allow(dead_code)]

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdminReq {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdminResp {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn endpoint_for_data_dir(data_dir: &Path) -> Result<String> {
    fs::create_dir_all(data_dir)?;
    let canon = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    #[cfg(unix)]
    {
        Ok(canon.join("admin.sock").to_string_lossy().into_owned())
    }
    #[cfg(windows)]
    {
        let raw = crate::agent::projects::strip_win_verbatim(&canon).to_ascii_lowercase();
        let digest = Sha256::digest(raw.as_bytes());
        let mut hex = String::with_capacity(16);
        for b in &digest[..8] {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        Ok(format!(r"\\.\pipe\clim-remote-admin-{hex}"))
    }
}

pub fn send_request(endpoint: &str, method: &str, params: Value) -> Result<AdminResp> {
    let line = serde_json::to_string(&AdminReq {
        method: method.to_owned(),
        params,
    })? + "\n";
    let mut stream = platform::connect(endpoint)?;
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line)?;
    ensure!(!resp_line.is_empty(), "empty admin IPC response");
    Ok(serde_json::from_str(&resp_line)?)
}

pub fn serve<F>(data_dir: &Path, endpoint: &str, handler: F) -> Result<()>
where
    F: Fn(AdminReq) -> AdminResp + Send + Sync + 'static,
{
    platform::serve(data_dir, endpoint, handler)
}

#[allow(dead_code)]
pub fn ok(value: Value) -> AdminResp {
    AdminResp {
        ok: true,
        result: Some(value),
        error: None,
    }
}

pub fn err(msg: impl Into<String>) -> AdminResp {
    AdminResp {
        ok: false,
        result: None,
        error: Some(msg.into()),
    }
}

pub fn handle_line<F>(raw: &str, handler: &F) -> String
where
    F: Fn(AdminReq) -> AdminResp,
{
    let resp = match serde_json::from_str::<AdminReq>(raw) {
        Ok(req) => handler(req),
        Err(e) => err(format!("invalid admin request: {e}")),
    };
    serde_json::to_string(&resp)
        .unwrap_or_else(|_| json!({"ok":false,"error":"encode"}).to_string())
        + "\n"
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::File,
        io::{self, Read},
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr,
        sync::Arc,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{PIPE_ACCESS_DUPLEX, ReadFile, WriteFile},
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    pub(super) fn connect(endpoint: &str) -> Result<Box<dyn ReadWrite>> {
        let f = File::options().read(true).write(true).open(endpoint)?;
        Ok(Box::new(f))
    }

    pub(super) trait ReadWrite: Read + Write + Send {}
    impl<T: Read + Write + Send> ReadWrite for T {}

    struct PipeStream(Arc<OwnedHandle>);
    impl Read for PipeStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut n = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            let ok = unsafe {
                ReadFile(
                    self.0.as_raw_handle(),
                    buf.as_mut_ptr(),
                    len,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(n as usize)
        }
    }
    impl Write for PipeStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut n = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            let ok = unsafe {
                WriteFile(
                    self.0.as_raw_handle(),
                    buf.as_ptr(),
                    len,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(n as usize)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn current_user_sd() -> Result<PSECURITY_DESCRIPTOR> {
        let mut token = ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let _token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        unsafe {
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        if unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        let mut sid_str: *mut u16 = ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_str) } == 0 || sid_str.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let mut len = 0usize;
        unsafe {
            while *sid_str.add(len) != 0 {
                len += 1;
            }
        }
        let sid_text =
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid_str, len) });
        unsafe { LocalFree(sid_str.cast()) };
        let sddl: Vec<u16> = std::ffi::OsStr::new(&format!("D:P(A;;GA;;;{sid_text})"))
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        } == 0
            || sd.is_null()
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(sd)
    }

    pub(super) fn serve<F>(_data_dir: &Path, endpoint: &str, handler: F) -> Result<()>
    where
        F: Fn(AdminReq) -> AdminResp + Send + Sync + 'static,
    {
        let name_w: Vec<u16> = std::ffi::OsStr::new(endpoint)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handler = Arc::new(handler);
        loop {
            let sd = current_user_sd()?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let raw = unsafe {
                CreateNamedPipeW(
                    name_w.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    &sa,
                )
            };
            unsafe { LocalFree(sd) };
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error().into());
            }
            let pipe = unsafe { OwnedHandle::from_raw_handle(raw) };
            let ok = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) };
            if ok == 0 {
                let e = unsafe { GetLastError() };
                if e != ERROR_PIPE_CONNECTED {
                    continue;
                }
            }
            let h = handler.clone();
            std::thread::spawn(move || {
                let shared = Arc::new(pipe);
                let mut reader = BufReader::new(PipeStream(shared.clone()));
                let mut writer = PipeStream(shared);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() && !line.is_empty() {
                    let out = handle_line(&line, &*h);
                    let _ = writer.write_all(out.as_bytes());
                    let _ = writer.flush();
                }
            });
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        io::{Read, Write},
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
        sync::Arc,
    };

    pub(super) trait ReadWrite: Read + Write + Send {}
    impl<T: Read + Write + Send> ReadWrite for T {}

    pub(super) fn connect(endpoint: &str) -> Result<Box<dyn ReadWrite>> {
        Ok(Box::new(UnixStream::connect(endpoint)?))
    }

    pub(super) fn serve<F>(data_dir: &Path, endpoint: &str, handler: F) -> Result<()>
    where
        F: Fn(AdminReq) -> AdminResp + Send + Sync + 'static,
    {
        fs::create_dir_all(data_dir)?;
        fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700))?;
        let _ = fs::remove_file(endpoint);
        let listener = UnixListener::bind(endpoint)?;
        fs::set_permissions(endpoint, fs::Permissions::from_mode(0o600))?;
        let handler = Arc::new(handler);
        for stream in listener.incoming().flatten() {
            let h = handler.clone();
            std::thread::spawn(move || {
                let Ok(mut writer) = stream.try_clone() else {
                    return;
                };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() && !line.is_empty() {
                    let out = handle_line(&line, &*h);
                    let _ = writer.write_all(out.as_bytes());
                    let _ = writer.flush();
                }
            });
        }
        Ok(())
    }
}
