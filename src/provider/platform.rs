//! 用户级密钥保护与模型发现。同步平台调用由上层放在后台线程执行。

use crate::model::Tool;
use anyhow::{Result, anyhow, ensure};
use url::{Host, Url};
use zeroize::Zeroizing;

#[cfg(windows)]
pub(crate) use native::{protect, unprotect};

#[cfg(not(windows))]
pub(crate) fn protect(_: &str) -> Result<Vec<u8>> {
    anyhow::bail!("Windows DPAPI required")
}

#[cfg(not(windows))]
pub(crate) fn unprotect(_: &[u8]) -> Result<Zeroizing<String>> {
    anyhow::bail!("Windows DPAPI required")
}

fn models_url(base_url: &str) -> Result<Url> {
    const INVALID: &str = "Invalid provider URL";
    let authority = base_url
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .ok_or_else(|| anyhow!(INVALID))?;
    // URL 解析器会自动清除某些空白和空 userinfo；原始输入也要检查。
    ensure!(
        base_url.len() <= 4096
            && !base_url.contains('\\')
            && !base_url
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            && !authority.is_empty()
            && !authority.contains('@'),
        INVALID
    );
    let mut url = Url::parse(base_url).map_err(|_| anyhow!(INVALID))?;
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.port_or_known_default().is_some_and(|p| p != 0)
            && !url.path().starts_with("//"),
        INVALID
    );
    ensure!(
        url.host().is_some() && matches!(url.scheme(), "https" | "http"),
        INVALID
    );
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/models") {
        path.to_owned()
    } else if path.split('/').any(|s| s == "v1") {
        format!("{path}/models")
    } else {
        format!("{path}/v1/models")
    };
    url.set_path(&path);
    Ok(url)
}

pub(crate) fn validate_url(base_url: &str) -> Result<()> {
    models_url(base_url).map(|_| ())
}

pub(crate) fn needs_http_consent(base_url: &str) -> bool {
    models_url(base_url).is_ok_and(|url| {
        url.scheme() == "http"
            && match url.host() {
                Some(Host::Ipv4(ip)) => !ip.is_loopback(),
                Some(Host::Ipv6(ip)) => !ip.is_loopback(),
                Some(Host::Domain(name)) => name != "localhost",
                None => true,
            }
    })
}

#[cfg(any(windows, test))]
fn parse_models(body: &[u8], key: &str) -> Result<Vec<String>> {
    use serde_json::Value;
    use std::collections::HashSet;

    const INVALID: &str = "Invalid model list";
    let root: Value = serde_json::from_slice(body).map_err(|_| anyhow!(INVALID))?;
    let items = root
        .as_array()
        .or_else(|| root.get("data").and_then(Value::as_array))
        .or_else(|| root.get("models").and_then(Value::as_array))
        .ok_or_else(|| anyhow!(INVALID))?;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for item in items {
        let Some(name) = item
            .as_str()
            .or_else(|| item.get("id").and_then(Value::as_str))
            .or_else(|| item.get("name").and_then(Value::as_str))
        else {
            continue;
        };
        let name = name.trim();
        if name.is_empty()
            || name.len() > 512
            || name.chars().any(char::is_control)
            || name == key
            || key.len() >= 8 && name.contains(key)
            || !seen.insert(name)
        {
            continue;
        }
        models.push(name.to_owned());
        ensure!(models.len() <= 4096, "Too many models");
    }
    ensure!(items.is_empty() || !models.is_empty(), INVALID);
    Ok(models)
}

#[cfg(windows)]
pub(crate) fn fetch_models(
    tool: Tool,
    base_url: &str,
    key: &str,
    token: bool,
) -> Result<Vec<String>> {
    ensure!(
        matches!(tool, Tool::Codex | Tool::Claude),
        "Unsupported provider"
    );
    ensure!(
        key.len() <= 8192 && key.bytes().all(|b| b.is_ascii_graphic()),
        "Invalid API key"
    );
    let url = models_url(base_url)?;
    let body = native::request(tool, &url, key, token)?;
    parse_models(&body, key)
}

#[cfg(not(windows))]
pub(crate) fn fetch_models(_: Tool, _: &str, _: &str, _: bool) -> Result<Vec<String>> {
    anyhow::bail!("Windows WinHTTP required")
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        ptr::{null, null_mut},
        slice,
    };
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    use zeroize::Zeroize;

    struct Blob(CRYPT_INTEGER_BLOB);

    impl Drop for Blob {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                // SAFETY: 成功返回的 DPAPI 输出由 LocalAlloc 分配，此处为唯一所有者。
                unsafe {
                    slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                    LocalFree(self.0.pbData.cast());
                }
            }
        }
    }

    impl Blob {
        fn bytes(&self) -> &[u8] {
            // SAFETY: 仅在成功且指针有效时读取，借用不超过 Blob 生命周期。
            unsafe { slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
        }
    }

    fn input(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
        ensure!(
            !data.is_empty() && data.len() <= 8 * 1024 * 1024,
            "Invalid key length"
        );
        Ok(CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        })
    }

    pub(crate) fn protect(value: &str) -> Result<Vec<u8>> {
        let source = input(value.as_bytes())?;
        let mut encrypted = Blob(CRYPT_INTEGER_BLOB::default());
        // SAFETY: 输入只读且在同步调用期间存活；不使用 LOCAL_MACHINE 或交互提示。
        let ok = unsafe {
            CryptProtectData(
                &source,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut encrypted.0,
            )
        };
        ensure!(
            ok != 0 && !encrypted.0.pbData.is_null(),
            "DPAPI protection failed"
        );
        Ok(encrypted.bytes().to_vec())
    }

    pub(crate) fn unprotect(data: &[u8]) -> Result<Zeroizing<String>> {
        let source = input(data)?;
        let mut decrypted = Blob(CRYPT_INTEGER_BLOB::default());
        // SAFETY: 输入只读且在同步调用期间存活；明文输出由 Blob 负责擦除。
        let ok = unsafe {
            CryptUnprotectData(
                &source,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut decrypted.0,
            )
        };
        ensure!(
            ok != 0 && !decrypted.0.pbData.is_null(),
            "DPAPI unprotection failed"
        );
        let plain =
            std::str::from_utf8(decrypted.bytes()).map_err(|_| anyhow!("Invalid key data"))?;
        Ok(Zeroizing::new(plain.to_owned()))
    }

    pub(super) fn request(
        tool: Tool,
        url: &Url,
        key: &str,
        token: bool,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let mut headers = Zeroizing::new(Vec::<u16>::with_capacity(key.len() + 160));
        headers.extend("Accept: application/json\r\n".encode_utf16());
        if tool == Tool::Claude {
            headers.extend("anthropic-version: 2023-06-01\r\n".encode_utf16());
        }
        if !key.is_empty() {
            let prefix = if tool == Tool::Claude && !token {
                "x-api-key: "
            } else {
                "Authorization: Bearer "
            };
            headers.extend(prefix.encode_utf16());
            headers.extend(key.encode_utf16());
            headers.extend("\r\n".encode_utf16());
        }
        headers.push(0);

        crate::online::request(url, headers, 1024 * 1024, false, None, &|| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_endpoints_preserve_prefix_and_reject_unsafe_urls() {
        for (base, path) in [
            ("https://service.invalid", "/v1/models"),
            ("https://service.invalid/gateway/v1/", "/gateway/v1/models"),
            ("https://service.invalid/v10", "/v10/v1/models"),
            ("https://service.invalid/v1/team", "/v1/team/models"),
            ("http://127.0.0.1:8080/api/models/", "/api/models"),
            ("http://[::1]:8080", "/v1/models"),
            ("http://localhost:8080", "/v1/models"),
        ] {
            assert_eq!(models_url(base).unwrap().path(), path);
        }
        for remote in [
            "http://service.invalid",
            "http://localhost.invalid",
            "http://192.168.1.10:8080/v1",
            "http://[2001:db8::1]",
        ] {
            assert!(validate_url(remote).is_ok() && needs_http_consent(remote));
        }
        for safe in [
            "http://127.0.0.1:8080",
            "http://localhost",
            "http://[::1]",
            "https://example.org",
        ] {
            assert!(!needs_http_consent(safe));
        }
        for bad in [
            "ftp://service.invalid",
            "http://127.0.0.1@service.invalid",
            "https://@service.invalid",
            "https://user:example@service.invalid",
            "https://service.invalid?key=example",
            "https://service.invalid/#fragment",
            "https://service.invalid:0",
            "file:///models",
            "https:///service.invalid",
            "https://service.invalid/\nheader",
        ] {
            let error = validate_url(bad).unwrap_err().to_string();
            assert!(!error.contains("example") && !error.contains("service.invalid"));
        }
    }

    #[test]
    fn model_lists_accept_known_shapes_without_echoing_inputs() {
        for body in [
            br#"{"data":[{"id":"one"},{"name":"two"},{"id":"one"}]}"#.as_slice(),
            br#"{"models":[{"name":"one"},{"id":"two"}]}"#,
            br#"["one","two","sample-placeholder"]"#,
        ] {
            assert_eq!(
                parse_models(body, "sample-placeholder").unwrap(),
                ["one", "two"]
            );
        }
        for bad in [
            b"sample-placeholder".as_slice(),
            br#"{"error":"sample-placeholder"}"#,
        ] {
            let error = parse_models(bad, "").unwrap_err().to_string();
            assert!(!error.contains("sample-placeholder"));
        }
    }

    #[test]
    #[cfg(windows)]
    fn dpapi_roundtrip_and_tamper_rejection() -> Result<()> {
        let sample = "local-fixture-测试";
        let mut blob = protect(sample)?;
        assert_ne!(blob, sample.as_bytes());
        assert_eq!(unprotect(&blob)?.as_str(), sample);
        blob[0] ^= 1;
        assert!(unprotect(&blob).is_err());
        Ok(())
    }

    #[cfg(windows)]
    fn serve_once(
        status: &'static str,
        body: Vec<u8>,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
            time::Duration,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let task = thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(std::time::Instant::now() < deadline, "No loopback request");
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => panic!("Loopback server failed: {err}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let size = stream.read(&mut chunk).unwrap();
                assert!(size != 0 && request.len() < 8192);
                request.extend_from_slice(&chunk[..size]);
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            let _ = stream.write_all(&body);
            String::from_utf8(request).unwrap().to_ascii_lowercase()
        });
        (base, task)
    }

    #[test]
    #[cfg(windows)]
    fn loopback_get_uses_only_the_selected_auth_scheme() -> Result<()> {
        let (url, handle) = serve_once("200 OK", br#"{"data":[{"id":"test"}]}"#.to_vec());
        assert_eq!(
            crate::provider::fetch_models(
                Tool::Claude,
                &format!("{url}/v1/messages"),
                "qa",
                None,
                true,
                true,
                false
            )
            .unwrap(),
            ["test"]
        );
        let headers = handle.join().unwrap();
        assert!(
            headers.starts_with("get /v1/models http/")
                && headers.contains("authorization: bearer qa")
                && !headers.contains("x-api-key:")
        );
        for tool in [Tool::Claude, Tool::Codex] {
            let (url, handle) = serve_once("200 OK", br#"{"data":[{"id":"local"}]}"#.to_vec());
            assert_eq!(
                fetch_models(tool, &url, "local-placeholder", false)?,
                ["local"]
            );
            let headers = handle.join().unwrap();
            assert!(headers.starts_with("get /v1/models http/"));
            assert_eq!(
                headers.contains("\r\nx-api-key: local-placeholder\r\n"),
                tool == Tool::Claude
            );
            assert_eq!(
                headers.contains("\r\nanthropic-version: 2023-06-01\r\n"),
                tool == Tool::Claude
            );
            assert_eq!(
                headers.contains("\r\nauthorization: bearer local-placeholder\r\n"),
                tool == Tool::Codex
            );
        }
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn stored_model_discovery_uses_only_the_active_key_for_the_original_endpoint() {
        use crate::model::{Provider, Settings};
        use crate::provider::{KeyAction, KeyChange, Managed};
        let mut prefs = Settings::default();
        let (url, handle) = serve_once("200 OK", br#"{"data":[{"id":"local"}]}"#.to_vec());
        let tool = Tool::Codex;
        let provider = Provider {
            id: 0,
            tool,
            name: "Loopback".into(),
            target: String::new(),
            managed: Some(Managed {
                base_url: url.clone(),
                ..Managed::new(tool)
            }),
        };
        prefs
            .put_managed(
                provider,
                String::new(),
                KeyChange::Replace("synthetic-first"),
            )
            .unwrap();
        let id = prefs.providers[0].id;
        prefs
            .change_key(
                id,
                KeyAction::Save {
                    id: None,
                    label: "second",
                    secret: "synthetic-second",
                },
            )
            .unwrap();
        prefs.change_key(id, KeyAction::Activate(2)).unwrap();
        let original = prefs.providers[0].managed.as_ref();
        assert!(
            crate::provider::fetch_models(
                tool,
                &format!("{url}/other"),
                "",
                original,
                false,
                false,
                false
            )
            .is_err()
        );
        assert_eq!(
            crate::provider::fetch_models(tool, &url, "", original, false, false, false).unwrap(),
            ["local"]
        );
        let headers = handle.join().unwrap();
        assert!(headers.contains("\r\nauthorization: bearer synthetic-second\r\n"));
        assert!(!headers.contains("synthetic-first"));
    }

    #[test]
    #[cfg(windows)]
    fn loopback_rejects_redirects_and_oversized_responses_without_disclosing_details() {
        let (url, handle) = serve_once(
            "302 Found\r\nLocation: /redirect",
            b"local-response".to_vec(),
        );
        let err = fetch_models(Tool::Codex, &url, "local-placeholder", false)
            .unwrap_err()
            .to_string();
        handle.join().unwrap();
        assert!(err.contains("302") && !err.contains(&url) && !err.contains("local-"));
        let (url, handle) = serve_once("200 OK", vec![b' '; 1024 * 1024 + 1]);
        let err = fetch_models(Tool::Claude, &url, "local-placeholder", false)
            .unwrap_err()
            .to_string();
        handle.join().unwrap();
        assert!(err.contains("too large"));
        assert!(fetch_models(Tool::Claude, &url, "line\r\ninjected", false).is_err());
    }
}
