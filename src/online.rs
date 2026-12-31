//! 公共目录 GET 和私有供应商请求共用系统传输层；不共用认证、代理或重定向。
use anyhow::{Result, ensure};
use url::Url;
use zeroize::Zeroizing;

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
        let mut data =
            crate::platform::online::request(&url, headers, limit, true, None, current, None)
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
    crate::platform::online::request(url, headers, limit, false, body, current, None)
}

#[cfg(test)]
const RELEASES: &str = "https://github.com/demo/store/releases/download/";
const MARKET_INDEX: &str = "plugin-store-v2/index.json";

pub(crate) const MAX_LOCATION: usize = 16 * 1024;
pub(crate) const RELEASE_PAGES: u8 = 5;
pub(crate) const RELEASE_PAGE_SIZE: usize = 10;
pub(crate) fn release_page(page: u8) -> String {
    let repo = env!("CLI_MANAGER_REPOSITORY");
    format!("https://api.github.com/repos/{repo}/releases?per_page={RELEASE_PAGE_SIZE}&page={page}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReleaseFetchError {
    Cancelled,
    InvalidEndpoint,
    ProxyInvalid,
    HttpStatus(u16),
    Network,
}

fn release_accept(raw: &str) -> Option<&'static str> {
    (1..=RELEASE_PAGES)
        .any(|page| raw == release_page(page))
        .then_some("application/vnd.github+json")
}

fn classify_release_error(error: &anyhow::Error, current: &dyn Fn() -> bool) -> ReleaseFetchError {
    let text = error.to_string();
    if !current() || text == "Cancelled" {
        return ReleaseFetchError::Cancelled;
    }
    if let Some(code) = text
        .strip_prefix("Request failed (HTTP ")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|digits| digits.parse::<u16>().ok())
    {
        return ReleaseFetchError::HttpStatus(code);
    }
    ReleaseFetchError::Network
}

pub(crate) fn release_get(
    proxy: &crate::connections::MarketProxy,
    raw: &str,
    limit: usize,
    current: &dyn Fn() -> bool,
) -> Result<Vec<u8>, ReleaseFetchError> {
    if release_accept(raw).is_none() || !(1..=512 * 1024).contains(&limit) {
        return Err(ReleaseFetchError::InvalidEndpoint);
    }
    if !current() {
        return Err(ReleaseFetchError::Cancelled);
    }
    let route = proxy
        .resolve()
        .map_err(|_| ReleaseFetchError::ProxyInvalid)?;
    release_transfer(raw, limit, current, |url, accept, limit, active| {
        #[cfg(any(windows, target_os = "macos"))]
        {
            if let Some((address, bypass)) = &route {
                return crate::platform::curl::json_request(
                    url,
                    accept,
                    limit,
                    active,
                    (address, bypass),
                );
            }
            let headers = Zeroizing::new(format!("Accept: {accept}\r\n"));
            crate::platform::online::request(url, headers, limit, true, None, active, None)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = (url, accept, limit, active);
            anyhow::bail!("Unsupported platform")
        }
    })
}

fn release_transfer(
    raw: &str,
    limit: usize,
    current: &dyn Fn() -> bool,
    mut request: impl FnMut(&Url, &str, usize, &dyn Fn() -> bool) -> Result<Zeroizing<Vec<u8>>>,
) -> Result<Vec<u8>, ReleaseFetchError> {
    let Some(accept) = release_accept(raw) else {
        return Err(ReleaseFetchError::InvalidEndpoint);
    };
    if !(1..=512 * 1024).contains(&limit) {
        return Err(ReleaseFetchError::InvalidEndpoint);
    }
    if !current() {
        return Err(ReleaseFetchError::Cancelled);
    }
    let url = Url::parse(raw).map_err(|_| ReleaseFetchError::InvalidEndpoint)?;
    let start = std::time::Instant::now();
    let active = || current() && start.elapsed() < std::time::Duration::from_secs(25);
    let mut data = request(&url, accept, limit, &active)
        .map_err(|err| classify_release_error(&err, current))?;
    if !current() {
        return Err(ReleaseFetchError::Cancelled);
    }
    if data.len() > limit {
        return Err(ReleaseFetchError::Network);
    }
    Ok(std::mem::take(&mut data))
}

/// 额度接口固定列出，令牌不会发往其他地址。查询参数只允许已编码的字符。
pub(crate) fn quota_endpoint(raw: &str) -> bool {
    let (base, query) = raw.split_once('?').unwrap_or((raw, ""));
    query.len() <= 512
        && query
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"=&%_.~-".contains(&b))
        && matches!(
            base,
            "https://api.anthropic.com/api/oauth/usage"
                | "https://chatgpt.com/backend-api/wham/usage"
                | "https://api.kimi.com/coding/v1/usages"
                | "https://api.kimi.ai/coding/v1/usages"
                | "https://api.kimi.com/coding/v1/me"
                | "https://api.kimi.ai/coding/v1/me"
                | "https://open.bigmodel.cn/api/monitor/usage/quota/limit"
                | "https://api.z.ai/api/monitor/usage/quota/limit"
                | "https://open.bigmodel.cn/api/biz/account/query-customer-account-report"
                | "https://api.z.ai/api/biz/account/query-customer-account-report"
                | "https://api.minimaxi.com/v1/api/openplatform/coding_plan/remains"
                | "https://api.minimax.io/v1/api/openplatform/coding_plan/remains"
                | "https://opencode.ai/zen/go/v1/usage"
                | "https://api.deepseek.com/user/balance"
                | "https://platform.deepseek.com/api/v0/users/get_user_summary"
                | "https://api.stepfun.com/v1/accounts"
                | "https://api.siliconflow.cn/v1/user/info"
                | "https://api.siliconflow.com/v1/user/info"
                | "https://openrouter.ai/api/v1/credits"
                | "https://api.novita.ai/v3/user/balance"
                | "https://api.xiaomimimo.com/v1/platform/balance"
                | "https://token-plan-cn.xiaomimimo.com/v1/platform/token_plan"
                | "https://ollama.com/api/balance"
                | "https://api.commandcode.ai/alpha/whoami"
                | "https://api.commandcode.ai/alpha/billing/credits"
                | "https://api.commandcode.ai/alpha/billing/subscriptions"
                | "https://api.commandcode.ai/alpha/usage/summary"
                | "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist"
                | "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota"
                | "https://grok.com/grok_api_v2.GrokBuildBilling/GetGrokCreditsConfig"
                | "https://cli-chat-proxy.grok.com/v1/settings"
        )
}

/// 带认证头的额度查询，有正文时为 POST。与市场下载共用全局代理规则，不跟随重定向。
pub(crate) fn quota_request(
    proxy: &crate::connections::MarketProxy,
    raw: &str,
    headers: Zeroizing<String>,
    body: Option<&[u8]>,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, ReleaseFetchError> {
    if !quota_endpoint(raw) || !(1..=512 * 1024).contains(&limit) {
        return Err(ReleaseFetchError::InvalidEndpoint);
    }
    let url = Url::parse(raw).map_err(|_| ReleaseFetchError::InvalidEndpoint)?;
    let route = proxy
        .resolve()
        .map_err(|_| ReleaseFetchError::ProxyInvalid)?;
    let current = || true;
    #[cfg(any(windows, target_os = "macos"))]
    let reply = match &route {
        Some((address, bypass)) => crate::platform::curl::authorized_request(
            &url,
            headers,
            limit,
            body,
            &current,
            (address, bypass),
        ),
        None => crate::platform::online::request(&url, headers, limit, true, body, &current, None),
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let reply: Result<Zeroizing<Vec<u8>>> = {
        let _ = (url, route, headers, body);
        Err(anyhow::anyhow!("Unsupported platform"))
    };
    reply.map_err(|err| classify_release_error(&err, &current))
}

pub(crate) fn plugin_index_url(base: &str) -> String {
    format!("{base}{MARKET_INDEX}")
}

// Check the original bytes, not just Url's canonical form: a default port,
// userinfo, escaped separator or dot segment must not be normalized away.
fn plugin_endpoint(base: &str, raw: &str) -> bool {
    let Some(path) = raw.strip_prefix(base) else {
        return false;
    };
    if matches!(path, MARKET_INDEX | "plugin-store-v1/index.json") {
        return true;
    }
    let Some((tag, file)) = path.split_once('/') else {
        return false;
    };
    let Some((run, attempt)) = tag.strip_prefix("plugins-").and_then(|p| p.split_once('-')) else {
        return false;
    };
    [run, attempt]
        .iter()
        .all(|v| !v.is_empty() && v.len() <= 20 && v.bytes().all(|b| b.is_ascii_digit()))
        && file.len() <= 255
        && file.ends_with(".fdplug")
        && !file.starts_with('.')
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn release_asset(raw: &str) -> Result<Url> {
    const REJECTED: &str = "插件下载重定向无效 / Invalid release redirect";
    ensure!(
        raw.len() <= MAX_LOCATION
            && raw
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'\\' | b'#'))
            && raw.starts_with(
                "https://release-assets.githubusercontent.com/github-production-release-asset/"
            ),
        REJECTED
    );
    let url = Url::parse(raw).map_err(|_| anyhow::anyhow!(REJECTED))?;
    ensure!(
        url.as_str() == raw && url.path().starts_with("/github-production-release-asset/"),
        REJECTED
    );
    Ok(url)
}

/// Each hop has a fresh anonymous session. The signed CDN URL is never logged,
/// passed in argv, returned to the catalog, or stored in its offline cache.
pub(crate) fn plugin_get(
    base: &str,
    proxy: &crate::connections::MarketProxy,
    raw: &str,
    limit: usize,
    current: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    ensure!(current(), "Cancelled");
    let route = proxy.resolve()?;
    plugin_transfer(
        base,
        raw,
        limit,
        current,
        |url, limit, current, location| {
            #[cfg(any(windows, target_os = "macos"))]
            {
                if let Some((address, bypass)) = &route {
                    return crate::platform::curl::plugin_request(
                    url,
                    limit,
                    current,
                    location,
                    (address, bypass),
                )
                .map_err(|_| {
                    anyhow::anyhow!(
                        "市场请求失败，请检查全局代理和网络 / Check your global proxy and network"
                    )
                });
                }
                let headers = Zeroizing::new("Accept: application/octet-stream\r\n".to_owned());
                crate::platform::online::request(url, headers, limit, true, None, current, location)
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                let _ = (url, limit, current, location);
                anyhow::bail!("Unsupported platform")
            }
        },
    )
}

fn plugin_transfer(
    base: &str,
    raw: &str,
    limit: usize,
    current: &dyn Fn() -> bool,
    mut request: impl FnMut(
        &Url,
        usize,
        &dyn Fn() -> bool,
        Option<&mut Zeroizing<String>>,
    ) -> Result<Zeroizing<Vec<u8>>>,
) -> Result<Vec<u8>> {
    ensure!(
        plugin_endpoint(base, raw) && (1..=32 * 1024 * 1024).contains(&limit),
        "Unsupported plugin endpoint"
    );
    let start = std::time::Instant::now();
    let active = || current() && start.elapsed() < std::time::Duration::from_secs(50);
    ensure!(active(), "Cancelled");
    let mut location = Zeroizing::new(String::new());
    let mut data = request(&Url::parse(raw)?, limit, &active, Some(&mut location))?;
    ensure!(active(), "Cancelled");
    if !location.is_empty() {
        let asset = release_asset(&location)?;
        data = request(&asset, limit, &active, None)?;
        ensure!(active(), "Cancelled");
    }
    ensure!(data.len() <= limit, "Response too large");
    Ok(std::mem::take(&mut data))
}

#[test]
fn release_get_only_authorizes_our_index_and_versioned_assets() {
    for invalid in [
        "https://github.com/demo/store/releases/download/plugins-1-1/a.zip",
        "https://github.com/demo/store/releases/download/plugin-store-v1/index.json?token=abc",
        "https://github.com/demo/store/releases/download/plugins-1-1/a%2fb.fdplug",
        "https://github.com/demo/store/releases/download/plugins-1-1/../a.fdplug",
        "https://github.com/demo/store/releases/download/plugins-1-1/a.fdplug#x",
        "https://github.com:443/demo/store/releases/download/plugin-store-v1/index.json",
        "https://user@github.com/demo/store/releases/download/plugin-store-v1/index.json",
        "https://github.com/other/store/releases/download/plugin-store-v1/index.json",
        "http://github.com/demo/store/releases/download/plugin-store-v1/index.json",
    ] {
        assert!(!plugin_endpoint(RELEASES, invalid));
    }
    assert!(plugin_endpoint(
        RELEASES,
        &format!("{RELEASES}plugins-128-1/example.focus-1.0.1-universal.fdplug")
    ));
    for tag in ["plugin-store-v1", "plugin-store-v2"] {
        let index = format!("{RELEASES}{tag}/index.json");
        assert!(plugin_endpoint(RELEASES, &index));
        assert!(!plugin_endpoint(
            RELEASES,
            &format!("{RELEASES}{tag}/index.json?x=1")
        ));
        assert!(!plugin_endpoint(
            RELEASES,
            &format!("{RELEASES}{tag}/another.json")
        ));
        assert_eq!(
            plugin_get(RELEASES, &Default::default(), &index, 1024, &|| false)
                .unwrap_err()
                .to_string(),
            "Cancelled"
        );
    }
    assert!(!plugin_endpoint(
        RELEASES,
        &format!("{RELEASES}plugin-store-v3/index.json")
    ));
    assert!(
        plugin_transfer(
            RELEASES,
            &plugin_index_url(RELEASES),
            32 * 1024 * 1024 + 1,
            &|| true,
            |_, _, _, _| unreachable!()
        )
        .is_err()
    );
}

#[test]
fn release_redirect_is_bounded_cancellable_and_does_not_expose_signed_queries() -> Result<()> {
    let index = plugin_index_url(RELEASES);
    let asset = "https://release-assets.githubusercontent.com/github-production-release-asset/123/asset?sig=a%2Fbc&sp=r";
    let mut requests = 0;
    let data = plugin_transfer(RELEASES, &index, 3, &|| true, |url, limit, _, location| {
        requests += 1;
        assert_eq!(limit, 3);
        if requests == 1 {
            assert_eq!(url.as_str(), index);
            location.unwrap().push_str(asset);
            Ok(Zeroizing::new(Vec::new()))
        } else {
            assert_eq!(url.as_str(), asset);
            assert!(location.is_none());
            Ok(Zeroizing::new(vec![1, 2, 3]))
        }
    })?;
    assert_eq!(requests, 2);
    assert_eq!(data, [1, 2, 3]);
    assert!(
        plugin_transfer(RELEASES, &index, 1, &|| true, |_, _, _, _| Ok(
            Zeroizing::new(vec![0, 1])
        ))
        .is_err()
    );
    let active = std::cell::Cell::new(true);
    let error = plugin_transfer(
        RELEASES,
        &index,
        10,
        &|| active.get(),
        |_, _, _, location| {
            location.unwrap().push_str(asset);
            active.set(false);
            Ok(Zeroizing::new(Vec::new()))
        },
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "Cancelled");
    for invalid in [
        asset.replace("https:", "http:"),
        asset.replace(".com/", ".com.attacker.example/"),
        asset.replace(".com/", ".com:8443/"),
        asset.replace("https://", "https://user@"),
        asset.replace("123/", "../../"),
        asset.replace("release-asset/", "other/"),
        format!("{asset}#fragment"),
        format!("{asset}\r\n"),
    ] {
        let error = plugin_transfer(RELEASES, &index, 128, &|| true, |_, _, _, location| {
            location.unwrap().push_str(&invalid);
            Ok(Zeroizing::new(Vec::new()))
        })
        .unwrap_err();
        assert!(!format!("{error:#}").contains("sig="));
    }
    Ok(())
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

#[test]
fn release_get_only_allows_exact_update_endpoints_and_maps_status() {
    for invalid in [
        &release_page(0),
        &release_page(RELEASE_PAGES + 1),
        &format!("{}&x=1", release_page(1)),
        "https://api.github.com/repos/dark-hxx/CLI-Manager/releases/latest",
        "https://github.bwm.de5.net/CLI-Manager/releases/latest/latest.json",
        "https://api.github.com/repos/dark-hxx/CLI-Manager-plugins/releases/latest",
        "https://github.bwm.de5.net/CLI-Manager/releases/latest/latest.json?x=1",
        "https://github.bwm.de5.net:443/CLI-Manager/releases/latest/latest.json",
        "https://user@github.bwm.de5.net/CLI-Manager/releases/latest/latest.json",
        "https://github.bwm.de5.net/CLI-Manager/releases/latest/latest.json#top",
        "https://api.github.com/repos/other/CLI-Manager/releases/latest",
        "https://api.github.com/repos/dark-hxx/CLI-Manager/releases",
        "https://evil.example/latest.json",
    ] {
        assert_eq!(
            release_get(&Default::default(), invalid, 1024, &|| true).unwrap_err(),
            ReleaseFetchError::InvalidEndpoint
        );
    }
    assert_eq!(
        release_get(&Default::default(), &release_page(1), 0, &|| true).unwrap_err(),
        ReleaseFetchError::InvalidEndpoint
    );
    assert_eq!(
        release_get(
            &Default::default(),
            &release_page(1),
            512 * 1024 + 1,
            &|| true
        )
        .unwrap_err(),
        ReleaseFetchError::InvalidEndpoint
    );
    assert_eq!(
        release_get(&Default::default(), &release_page(1), 1024, &|| false).unwrap_err(),
        ReleaseFetchError::Cancelled
    );

    let data = release_transfer(&release_page(1), 64, &|| true, |url, accept, _, _| {
        assert_eq!(url.as_str(), &release_page(1));
        assert_eq!(accept, "application/vnd.github+json");
        Ok(Zeroizing::new(br#"{"version":"1.5.5"}"#.to_vec()))
    })
    .unwrap();
    assert_eq!(data, br#"{"version":"1.5.5"}"#);

    let err = release_transfer(&release_page(1), 64, &|| true, |_, accept, _, _| {
        assert_eq!(accept, "application/vnd.github+json");
        anyhow::bail!("Request failed (HTTP 429)")
    })
    .unwrap_err();
    assert_eq!(err, ReleaseFetchError::HttpStatus(429));

    let err = release_transfer(&release_page(1), 4, &|| true, |_, _, _, _| {
        Ok(Zeroizing::new(vec![1, 2, 3, 4, 5]))
    })
    .unwrap_err();
    assert_eq!(err, ReleaseFetchError::Network);
}
