//! 公共目录 GET 和私有供应商请求共用系统传输层；不共用认证、代理或重定向。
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
    #[cfg(any(windows, target_os = "macos"))]
    {
        let headers = zeroize::Zeroizing::new("Accept: */*\r\n".to_owned());
        let mut data = crate::platform::online::request(&url, headers, limit, true, None, current)
            .map_err(|e| e.to_string())?;
        Ok(std::mem::take(&mut data))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("Unsupported platform".into())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn private(
    url: &Url,
    headers: zeroize::Zeroizing<String>,
    limit: usize,
    body: Option<&[u8]>,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<zeroize::Zeroizing<Vec<u8>>> {
    crate::platform::online::request(url, headers, limit, false, body, current)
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
