//! System curl, with one request per child. No shell, ~/.curlrc or secret argv.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

const FAILED: &str = "HTTP request failed";

// curl --config accepts backslash escapes and one directive per line.
// Escape multiline text as well as JSON; never accept a second directive.
fn option(config: &mut String, name: &str, value: &str) -> Result<()> {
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

pub(crate) fn request(
    url: &Url,
    headers: Zeroizing<String>,
    limit: usize,
    public: bool,
    payload: Option<&[u8]>,
    current: &dyn Fn() -> bool,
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
    ensure!(
        payload.is_none_or(|b| !public && b.len() <= 64 * 1024),
        FAILED
    );
    let bytes = headers.len() + payload.map_or(0, <[u8]>::len);
    let mut config = Zeroizing::new(String::with_capacity(url.as_str().len() + 2 * bytes + 1024));
    option(&mut config, "url", url.as_str())?;
    for h in headers.split_terminator("\r\n") {
        ensure!(
            h.split_once(':').is_some_and(|(name, _)| !name.is_empty()
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')),
            FAILED
        );
        option(&mut config, "header", h)?;
    }
    drop(headers);
    if let Some(bytes) = payload {
        option(
            &mut config,
            "data-raw",
            std::str::from_utf8(bytes).context(FAILED)?,
        )?;
    }
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear().args([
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
        "%{http_code}",
    ]);
    if public {
        cmd.arg("--compressed");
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
    let transfer = transfer(&mut child, config, limit, current);
    if transfer.is_err() {
        let _ = child.kill();
    }
    let exit = child.wait().context(FAILED)?;
    let mut body = transfer?;
    ensure!(current(), "Cancelled");
    ensure!(exit.code() != Some(63), "Response too large");
    ensure!(exit.success() && body.len() >= 3, FAILED);
    let len = body.len() - 3;
    let status = std::str::from_utf8(&body[len..])
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .context(FAILED)?;
    ensure!(
        if public {
            status == 200
        } else {
            (200..300).contains(&status)
        },
        "Request failed (HTTP {status})"
    );
    body.truncate(len);
    Ok(body)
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
                    &|| true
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
                let err = request(&url, Zeroizing::new(String::new()), 8, false, None, &|| {
                    !stall || !connected.load(std::sync::atomic::Ordering::Acquire)
                })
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
