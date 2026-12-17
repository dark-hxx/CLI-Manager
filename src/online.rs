//! 公共目录 GET 和私有供应商请求共用 WinHTTP；不共用认证、代理或重定向。
use url::Url;

pub(crate) fn get(url: &str, limit: usize, current: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
    let url = Url::parse(url).map_err(|_| "Invalid URL")?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.host_str(),
            Some("api.github.com" | "raw.githubusercontent.com" | "openrouter.ai")
        )
        || limit > 32 * 1024 * 1024
    {
        return Err("Unsupported endpoint".into());
    }
    if !current() {
        return Err("Cancelled".into());
    }
    #[cfg(windows)]
    {
        let headers = zeroize::Zeroizing::new("Accept: */*\r\n\0".encode_utf16().collect());
        let mut data =
            request(&url, headers, limit, true, None, current).map_err(|e| e.to_string())?;
        Ok(std::mem::take(&mut data))
    }
    #[cfg(not(windows))]
    Err("Windows WinHTTP required".into())
}

#[cfg(windows)]
pub(crate) use native::request;

#[cfg(windows)]
mod native {
    use super::Url;
    use anyhow::{Result, anyhow, ensure};
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
        time::{Duration, Instant},
    };
    use windows_sys::{Win32::Networking::WinHttp::*, core::w};
    use zeroize::{Zeroize, Zeroizing};
    struct Handle(*mut c_void);

    impl Handle {
        fn new(raw: *mut c_void) -> Result<Self> {
            ensure!(!raw.is_null(), "WinHTTP initialization failed");
            Ok(Self(raw))
        }

        fn set(&self, option: u32, value: u32) -> Result<()> {
            // SAFETY: 仅用于 DWORD 选项，同步调用期间 value 有效。
            let ok = unsafe {
                WinHttpSetOption(
                    self.0,
                    option,
                    (&raw const value).cast(),
                    size_of::<u32>() as u32,
                )
            };
            ensure!(ok != 0, "WinHTTP configuration failed");
            Ok(())
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: 非空的独占 WinHTTP 句柄，仅关闭一次。
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain([0]).collect()
    }

    pub(crate) fn request(
        url: &Url,
        mut headers: Zeroizing<Vec<u16>>,
        limit: usize,
        public: bool,
        json: Option<&[u8]>,
        current: &dyn Fn() -> bool,
    ) -> Result<Zeroizing<Vec<u8>>> {
        const FAILED: &str = "HTTPS request failed";
        ensure!(current(), "Cancelled");
        let (method, data, bytes) = match json {
            Some(body) => {
                ensure!(!public && body.len() <= 64 * 1024, FAILED);
                (
                    w!("POST"),
                    body.as_ptr().cast::<c_void>(),
                    body.len() as u32,
                )
            }
            None => (w!("GET"), null(), 0),
        };
        let start = Instant::now();
        let secure = url.scheme() == "https";
        let host = url.host_str().ok_or_else(|| anyhow!(FAILED))?;
        // 供应商请求由调用方确认明文地址；localhost 固定使用回环，私有请求不经系统代理。
        let host = wide(if !secure && host == "localhost" {
            "127.0.0.1"
        } else {
            host
        });
        let port = url.port_or_known_default().ok_or_else(|| anyhow!(FAILED))?;
        let path = wide(&url[url::Position::BeforePath..url::Position::AfterQuery]);
        // SAFETY: 同步 WinHTTP，不保留回调或借用缓冲区。所有宽字符串以 NUL 结尾；
        // request、connection、session 按声明逆序释放，证书校验使用系统默认策略。
        unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("CLI-Manager"),
                if public {
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
                } else {
                    WINHTTP_ACCESS_TYPE_NO_PROXY
                },
                null(),
                null(),
                0,
            ))?;
            ensure!(
                WinHttpSetTimeouts(
                    session.0,
                    3000,
                    if public { 8000 } else { 4000 },
                    4000,
                    if json.is_some() {
                        25000
                    } else if public {
                        12000
                    } else {
                        5000
                    }
                ) != 0,
                FAILED
            );
            session.set(WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
            let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
            let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                method,
                path.as_ptr(),
                null(),
                null(),
                null(),
                flags,
            ))?;
            request.set(
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_REDIRECTS
                    | WINHTTP_DISABLE_COOKIES
                    | WINHTTP_DISABLE_AUTHENTICATION,
            )?;
            if public {
                request.set(
                    WINHTTP_OPTION_DECOMPRESSION,
                    WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
                )?;
            }
            request.set(WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 64 * 1024)?;
            ensure!(current(), "Cancelled");
            ensure!(
                WinHttpSendRequest(
                    request.0,
                    headers.as_ptr(),
                    (headers.len() - 1) as u32,
                    data,
                    bytes,
                    bytes,
                    0
                ) != 0,
                FAILED
            );
            headers.zeroize();
            ensure!(WinHttpReceiveResponse(request.0, null_mut()) != 0, FAILED);
            let mut status = 0u32;
            let mut len = size_of::<u32>() as u32;
            ensure!(
                WinHttpQueryHeaders(
                    request.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&raw mut status).cast(),
                    &mut len,
                    null_mut()
                ) != 0,
                FAILED
            );
            ensure!(
                if public {
                    status == 200
                } else {
                    (200..300).contains(&status)
                },
                "Request failed (HTTP {status})"
            );
            let mut body = Zeroizing::new(Vec::with_capacity(limit.min(64 * 1024)));
            let mut buffer = Zeroizing::new([0u8; 8192]);
            loop {
                ensure!(
                    start.elapsed()
                        < Duration::from_secs(if json.is_some() {
                            30
                        } else if public {
                            25
                        } else {
                            15
                        }),
                    "Request timed out"
                );
                ensure!(current(), "Cancelled");
                let mut read = 0u32;
                ensure!(
                    WinHttpReadData(
                        request.0,
                        buffer.as_mut_ptr().cast(),
                        buffer.len() as u32,
                        &mut read
                    ) != 0,
                    FAILED
                );
                if read == 0 {
                    break;
                }
                ensure!(body.len() + read as usize <= limit, "Response too large");
                body.extend_from_slice(&buffer[..read as usize]);
            }
            Ok(body)
        }
    }
}

#[test]
fn rejects_unsafe_downloads_or_cancelled_requests_before_connecting() {
    for bad in [
        "http://api.github.com/",
        "https://untrusted.invalid/",
        "https://openrouter.ai@untrusted.invalid/",
        "https://user@api.github.com/",
        "https://api.github.com:8443/",
    ] {
        assert_eq!(
            get(bad, 1024, &|| true).unwrap_err(),
            "Unsupported endpoint"
        );
    }
    assert_eq!(
        get("https://api.github.com/", 1024, &|| false).unwrap_err(),
        "Cancelled"
    );
}
