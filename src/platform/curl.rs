//! System curl, with one request per child. No shell, ~/.curlrc or secret argv.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    process::{Child, Stdio},
    sync::mpsc,
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

const FAILED: &str = "HTTP request failed";

// curl --config accepts backslash escapes and one directive per line.
// Escape multiline text as well as JSON; never accept a second directive.
pub(super) fn option(config: &mut String, name: &str, value: &str) -> Result<()> {
    ensure!(
        !value
            .bytes()
            .any(|b| b.is_ascii_control()
                && !(name == "data-raw" && matches!(b, b'\r' | b'\n' | b'\t'))),
        FAILED
    );
    config.push_str(name);
    config.push_str(" = \"");
    for ch in value.chars() {
        match ch {
            '\\' => config.push_str("\\\\"),
            '"' => config.push_str("\\\""),
            '\r' => config.push_str("\\r"),
            '\n' => config.push_str("\\n"),
            '\t' => config.push_str("\\t"),
            ch => config.push(ch),
        }
    }
    config.push_str("\"\n");
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn request(
    url: &Url,
    headers: Zeroizing<String>,
    limit: usize,
    public: bool,
    payload: Option<&[u8]>,
    current: &dyn Fn() -> bool,
    location: Option<&mut Zeroizing<String>>,
) -> Result<Zeroizing<Vec<u8>>> {
    send(
        url,
        headers,
        limit,
        public,
        payload,
        current,
        Route {
            location,
            proxy: None,
        },
    )
}

struct Route<'a> {
    location: Option<&'a mut Zeroizing<String>>,
    proxy: Option<(&'a str, &'a str)>,
}

pub(crate) fn plugin_request(
    url: &Url,
    limit: usize,
    current: &dyn Fn() -> bool,
    location: Option<&mut Zeroizing<String>>,
    proxy: (&str, &str),
) -> Result<Zeroizing<Vec<u8>>> {
    send(
        url,
        Zeroizing::new("Accept: application/octet-stream\r\n".into()),
        limit,
        true,
        None,
        current,
        Route {
            location,
            proxy: Some(proxy),
        },
    )
}

pub(crate) fn json_request(
    url: &Url,
    accept: &str,
    limit: usize,
    current: &dyn Fn() -> bool,
    proxy: (&str, &str),
) -> Result<Zeroizing<Vec<u8>>> {
    send(
        url,
        Zeroizing::new(format!("Accept: {accept}\r\n")),
        limit,
        true,
        None,
        current,
        Route {
            location: None,
            proxy: Some(proxy),
        },
    )
}

/// 经全局代理发送带认证头的 GET 或 POST。请求头走标准输入，不出现在命令行。
pub(crate) fn authorized_request(
    url: &Url,
    headers: Zeroizing<String>,
    limit: usize,
    payload: Option<&[u8]>,
    current: &dyn Fn() -> bool,
    proxy: (&str, &str),
) -> Result<Zeroizing<Vec<u8>>> {
    send(
        url,
        headers,
        limit,
        true,
        payload,
        current,
        Route {
            location: None,
            proxy: Some(proxy),
        },
    )
}

#[cfg(windows)]
pub(super) fn system_curl() -> Result<std::process::Command> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    // SAFETY: provide the full writable buffer length, check for truncation.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!((1..buf.len()).contains(&len), FAILED);
    let dir = std::path::PathBuf::from(String::from_utf16(&buf[..len]).context(FAILED)?);
    Ok(super::windows::hidden_command(dir.join("curl.exe")))
}

fn send(
    url: &Url,
    headers: Zeroizing<String>,
    limit: usize,
    public: bool,
    payload: Option<&[u8]>,
    current: &dyn Fn() -> bool,
    Route { location, proxy }: Route<'_>,
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(current(), "Cancelled");
    ensure!(
        limit <= 32 * 1024 * 1024 && headers.len() <= 64 * 1024,
        FAILED
    );
    ensure!(
        matches!(url.scheme(), "https" | "http") && (!public || url.scheme() == "https"),
        FAILED
    );
    ensure!(payload.is_none_or(|b| b.len() <= 64 * 1024), FAILED);
    let bytes = headers.len() + payload.map_or(0, <[u8]>::len);
    let mut config = Zeroizing::new(String::with_capacity(url.as_str().len() + 2 * bytes + 1024));
    option(&mut config, "url", url.as_str())?;
    for h in headers.split_terminator("\r\n") {
        ensure!(
            h.split_once(':').is_some_and(|(name, _)| !name.is_empty()
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')),
            FAILED
        );
        // curl 把“名称:”当作删除请求头，发送空值要写成“名称;”。
        match h.strip_suffix(':') {
            Some(name) => option(&mut config, "header", &format!("{name};"))?,
            None => option(&mut config, "header", h)?,
        }
    }
    drop(headers);
    // 配置文本写不了 NUL，二进制正文改用临时文件，以相对路径引用。
    let binary = payload
        .filter(|bytes| bytes.contains(&0))
        .map(|bytes| -> Result<_> {
            let dir = tempfile::tempdir().context(FAILED)?;
            std::fs::write(dir.path().join("body"), bytes).context(FAILED)?;
            Ok(dir)
        })
        .transpose()?;
    if binary.is_some() {
        option(&mut config, "data-binary", "@body")?;
    } else if let Some(bytes) = payload {
        option(
            &mut config,
            "data-raw",
            std::str::from_utf8(bytes).context(FAILED)?,
        )?;
    }
    let capture = location.is_some() && public && payload.is_none();
    #[cfg(windows)]
    let mut cmd = system_curl()?;
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("/usr/bin/curl");
    cmd.env_clear();
    if let Some(dir) = &binary {
        cmd.current_dir(dir.path());
    }
    // Winsock cannot find its providers with an empty Windows environment.
    #[cfg(windows)]
    {
        let root = std::path::Path::new(cmd.get_program())
            .parent()
            .and_then(std::path::Path::parent)
            .context(FAILED)?
            .to_owned();
        cmd.env("SystemRoot", root);
    }
    cmd.args([
        "-q",
        "--silent",
        "--globoff",
        "--user-agent",
        "CLI-Manager",
        "--proto",
        if public { "=https" } else { "=http,https" },
        "--max-redirs",
        "0",
        "--connect-timeout",
        if public { "8" } else { "5" },
        "--max-time",
        if payload.is_some() {
            "30"
        } else if public {
            "25"
        } else {
            "20"
        },
        "--max-filesize",
        &limit.to_string(),
        "--write-out",
        if capture {
            "\n%{redirect_url}%{http_code}"
        } else {
            "%{http_code}"
        },
    ]);
    if public {
        cmd.arg("--compressed");
    }
    if let Some((address, bypass)) = proxy {
        ensure!(public, FAILED);
        // Keep credentials off argv, inherited environment and diagnostics.
        option(&mut config, "proxy", address)?;
        option(&mut config, "noproxy", bypass)?;
    } else if public {
        for var in [
            "https_proxy",
            "HTTPS_PROXY",
            "all_proxy",
            "ALL_PROXY",
            "no_proxy",
            "NO_PROXY",
        ] {
            if let Some(value) = std::env::var_os(var) {
                cmd.env(var, value);
            }
        }
    } else {
        cmd.args(["--noproxy", "*"]);
    }
    if url.scheme() == "http" && url.host_str() == Some("localhost") {
        let port = url.port_or_known_default().context(FAILED)?;
        cmd.args(["--resolve", &format!("localhost:{port}:127.0.0.1")]);
    }
    ensure!(current(), "Cancelled");
    let mut child = cmd
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(FAILED)?;
    let pipe_limit = if capture {
        limit + 1 + crate::online::MAX_LOCATION
    } else {
        limit
    };
    let transfer = transfer(&mut child, config, pipe_limit, current);
    if transfer.is_err() {
        let _ = child.kill();
    }
    let exit = child.wait().context(FAILED)?;
    let mut body = transfer?;
    ensure!(current(), "Cancelled");
    ensure!(exit.code() != Some(63), "Response too large");
    ensure!(exit.success(), FAILED);
    parse_reply(
        &mut body,
        limit,
        public,
        if capture { location } else { None },
    )?;
    Ok(body)
}

// Only the initial Release request appends a redirect URL. Never use curl -L.
// A binary body may end in newlines, so only strip curl's final separator.
fn parse_reply(
    body: &mut Zeroizing<Vec<u8>>,
    limit: usize,
    public: bool,
    location: Option<&mut Zeroizing<String>>,
) -> Result<()> {
    ensure!(body.len() >= 3, FAILED);
    let len = body.len() - 3;
    let status = std::str::from_utf8(&body[len..])
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .context(FAILED)?;
    let len = if let Some(location) = location {
        let separator = body[..len]
            .iter()
            .rposition(|&b| b == b'\n')
            .context(FAILED)?;
        let url = &body[separator + 1..len];
        if status == 302 {
            ensure!(
                !url.is_empty() && url.len() <= crate::online::MAX_LOCATION,
                FAILED
            );
            location.push_str(std::str::from_utf8(url).context(FAILED)?);
            *body = Zeroizing::new(Vec::new());
            return Ok(());
        }
        ensure!(url.is_empty(), FAILED);
        separator
    } else {
        len
    };
    ensure!(
        if public {
            status == 200
        } else {
            (200..300).contains(&status)
        },
        "Request failed (HTTP {status})"
    );
    ensure!(len <= limit, "Response too large");
    body.truncate(len);
    Ok(())
}

fn transfer(
    child: &mut Child,
    config: Zeroizing<String>,
    limit: usize,
    current: &dyn Fn() -> bool,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut stdin = child.stdin.take().context(FAILED)?;
    let stdout = child.stdout.take().context(FAILED)?;
    // Keep cancellation responsive even while curl waits for DNS or a stalled
    // server. Killing and reaping the child closes both ends on every error.
    let (send, receive) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .spawn(move || {
            let result = (|| -> Result<_> {
                stdin.write_all(config.as_bytes()).context(FAILED)?;
                drop(stdin);
                drop(config);
                let mut body = Zeroizing::new(Vec::new());
                // Also bound decompressed/chunked replies on older curl builds.
                stdout
                    .take((limit + 4) as u64)
                    .read_to_end(&mut body)
                    .context(FAILED)?;
                ensure!(body.len() <= limit + 3, "Response too large");
                Ok(body)
            })();
            let _ = send.send(result);
        })
        .context(FAILED)?;
    loop {
        if !current() {
            let _ = child.kill();
            let _ = reader.join();
            anyhow::bail!("Cancelled");
        }
        match receive.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => anyhow::bail!(FAILED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, time::Instant};

    #[test]
    fn market_proxy_tunnels_https_and_respects_bypass_without_exposing_auth() -> Result<()> {
        // Both paths end locally. The proxy rejects CONNECT before any TLS or DNS lookup.
        let proxy = TcpListener::bind("127.0.0.1:0")?;
        let origin = TcpListener::bind("127.0.0.1:0")?;
        proxy.set_nonblocking(true)?;
        origin.set_nonblocking(true)?;
        let url = Url::parse(&format!("https://{}/index.json", origin.local_addr()?))?;
        let address = format!("http://test:fixture-only@{}", proxy.local_addr()?);
        for bypass in ["", "127.0.0.1"] {
            let result = std::thread::scope(|scope| -> Result<_> {
                let task =
                    scope.spawn(|| plugin_request(&url, 1024, &|| true, None, (&address, bypass)));
                let start = Instant::now();
                let listener = if bypass.is_empty() { &proxy } else { &origin };
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(5)
                                && !task.is_finished() =>
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => return Err(e.into()),
                    }
                };
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(4)))?;
                if bypass.is_empty() {
                    let mut buf = vec![];
                    std::io::BufRead::read_until(
                        &mut std::io::BufReader::new(&stream),
                        b'\n',
                        &mut buf,
                    )?;
                    assert_eq!(
                        buf,
                        format!("CONNECT {} HTTP/1.1\r\n", origin.local_addr()?).as_bytes()
                    );
                    stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
                }
                drop(stream);
                Ok(task.join().unwrap())
            })?;
            let error = format!("{:#}", result.unwrap_err());
            assert!(!error.contains("fixture-only"));
        }
        Ok(())
    }

    #[test]
    fn release_reply_separates_binary_body_and_forbids_extra_hops() -> Result<()> {
        let mut location = Zeroizing::new(String::new());
        let mut body = Zeroizing::new(b"abc\n\n200".to_vec());
        parse_reply(&mut body, 4, true, Some(&mut location))?;
        assert_eq!(body.as_slice(), b"abc\n");
        assert!(location.is_empty());

        let mut body = Zeroizing::new(b"too large\n200".to_vec());
        assert!(parse_reply(&mut body, 4, true, Some(&mut location)).is_err());
        let mut first = Zeroizing::new(b"ignored\nhttps://example.com/a?sig=x302".to_vec());
        parse_reply(&mut first, 128, true, Some(&mut location))?;
        assert_eq!(location.as_str(), "https://example.com/a?sig=x");
        assert!(first.is_empty());
        for public in [true, false] {
            let mut next = Zeroizing::new(b"ignored302".to_vec());
            assert!(parse_reply(&mut next, 128, public, None).is_err());
        }
        Ok(())
    }

    #[test]
    fn curl_config_quotes_json_and_rejects_injected_directives() -> Result<()> {
        let mut config = String::new();
        option(&mut config, "data-raw", r#"{"text":"引号\"与\\路径"}"#)?;
        assert_eq!(
            config,
            "data-raw = \"{\\\"text\\\":\\\"引号\\\\\\\"与\\\\\\\\路径\\\"}\"\n"
        );
        for value in ["x: y\nurl = http://invalid", "x: y\rfoo", "x:\0"] {
            assert!(option(&mut config, "header", value).is_err());
        }
        let url = Url::parse("http://127.0.0.1/")?;
        for (headers, public) in [("@file\r\n", false), ("Accept: */*\r\n", true)] {
            assert!(
                request(
                    &url,
                    Zeroizing::new(headers.into()),
                    128,
                    public,
                    None,
                    &|| true,
                    None
                )
                .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn bounded_pipe_rejects_chunked_overflow_and_cancels_a_stalled_read() -> Result<()> {
        for stall in [true, false] {
            let server = TcpListener::bind("127.0.0.1:0")?;
            server.set_nonblocking(true)?;
            let url = Url::parse(&format!("http://{}/", server.local_addr()?))?;
            let connected = std::sync::atomic::AtomicBool::new(false);
            let start = Instant::now();
            std::thread::scope(|scope| -> Result<()> {
                let worker = scope.spawn(|| -> Result<()> {
                    let mut client = loop {
                        match server.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(5) => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Err(e) => return Err(e.into()),
                        }
                    };
                    client.set_nonblocking(false)?;
                    client.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut buf = [0; 1024];
                    ensure!(client.read(&mut buf)? > 0);
                    connected.store(true, std::sync::atomic::Ordering::Release);
                    if stall {
                        // The caller must close the connection on cancellation.
                        loop {
                            match client.read(&mut buf) {
                                Ok(0) => break,
                                Ok(_) => continue,
                                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
                                Err(e) => return Err(e.into()),
                            }
                        }
                    } else {
                        client.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n9\r\n123456789\r\n0\r\n\r\n")?;
                    }
                    Ok(())
                });
                let err = request(
                    &url,
                    Zeroizing::new(String::new()),
                    8,
                    false,
                    None,
                    &|| !stall || !connected.load(std::sync::atomic::Ordering::Acquire),
                    None,
                )
                .unwrap_err();
                worker.join().unwrap()?;
                assert_eq!(
                    err.to_string(),
                    if stall {
                        "Cancelled"
                    } else {
                        "Response too large"
                    }
                );
                Ok(())
            })?;
        }
        Ok(())
    }
}
