//! Only the provider's model list. Never load ~/.curlrc, proxy settings or
//! credentials from the environment. Send secret headers over a private pipe.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};
use url::Url;
use zeroize::Zeroizing;

const FAILED: &str = "Model list request failed";
const LIMIT: usize = 1024 * 1024;

pub(crate) fn request(url: &Url, headers: Zeroizing<String>) -> Result<Zeroizing<Vec<u8>>> {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear().args([
        "-q",
        "--silent",
        "--globoff",
        "--proto",
        "=http,https",
        "--noproxy",
        "*",
        "--max-redirs",
        "0",
        "--connect-timeout",
        "5",
        "--max-time",
        "20",
        "--max-filesize",
        &LIMIT.to_string(),
        "--header",
        "@-",
        "--write-out",
        "%{http_code}",
    ]);
    if url.scheme() == "http" && url.host_str() == Some("localhost") {
        let port = url.port_or_known_default().context(FAILED)?;
        cmd.args(["--resolve", &format!("localhost:{port}:127.0.0.1")]);
    }
    let mut child = cmd
        .args(["--url", url.as_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(FAILED)?;
    let mut body = Zeroizing::new(Vec::new());
    // Older curl versions enforce max-filesize only for a known Content-Length.
    // Allow three status digits, plus one byte to detect chunked overflow.
    let transfer = (|| -> Result<()> {
        child
            .stdin
            .take()
            .context(FAILED)?
            .write_all(headers.as_bytes())
            .context(FAILED)?;
        drop(headers);
        child
            .stdout
            .take()
            .context(FAILED)?
            .take((LIMIT + 4) as u64)
            .read_to_end(&mut body)
            .context(FAILED)?;
        ensure!(body.len() <= LIMIT + 3, "Response too large");
        Ok(())
    })();
    if transfer.is_err() {
        let _ = child.kill();
    }
    let exit = child.wait().context(FAILED)?;
    transfer?;
    ensure!(exit.code() != Some(63), "Response too large");
    ensure!(exit.success() && body.len() >= 3, FAILED);
    let len = body.len() - 3;
    let status = std::str::from_utf8(&body[len..])
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .context(FAILED)?;
    ensure!(
        (200..300).contains(&status),
        "Request failed (HTTP {status})"
    );
    body.truncate(len);
    Ok(body)
}
