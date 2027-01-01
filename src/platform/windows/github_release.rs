//! One bounded HTTPS transfer, only after an explicit package action.
//! The plugin chooses and verifies a release. It cannot supply URLs or output paths.
use crate::{
    connections::MarketProxy,
    platform::curl::{option, system_curl},
    settings::{MAX_COMPONENT_DOWNLOAD_TIMEOUT, MIN_COMPONENT_DOWNLOAD_TIMEOUT},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fmt,
    io::{Read, Write},
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const FAILED: &str = "下载失败，请检查网络或全局代理 / Check network or global proxy";

#[derive(Debug)]
pub(crate) enum FetchError {
    Cancelled,
    Timeout(u16),
    Failed(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("已取消下载 / Download cancelled"),
            Self::Timeout(secs) => write!(
                f,
                "下载超时（上限 {secs} 秒），可在「设置 → 代理配置」调大超时或改用本地安装包 / Download timed out ({secs}s limit). Increase timeout in Proxy settings or install from a local ZIP."
            ),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for FetchError {}

pub(crate) struct FetchOptions<'a> {
    pub timeout_secs: u16,
    pub cancel: &'a AtomicBool,
    pub on_progress: &'a (dyn Fn(u64, Option<u64>, u64) + Sync),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    service: String,
    repository: String,
    asset: Option<(String, String)>,
}

fn part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 180
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn endpoint(action: &str, reply: serde_json::Value) -> Result<(String, bool)> {
    let req: Request = serde_json::from_value(reply)?;
    ensure!(req.service == "githubRelease", "Invalid service");
    let repo = req.repository;
    let (owner, project) = repo.split_once('/').context("Invalid GitHub repo")?;
    ensure!(part(owner) && part(project), "Invalid GitHub repo");
    match (action, req.asset) {
        ("component.check", None) => Ok((
            format!("https://api.github.com/repos/{repo}/releases?per_page=20"),
            false,
        )),
        ("component.install" | "component.update" | "component.upgrade", Some((tag, name)))
            if part(&tag) && part(&name) =>
        {
            Ok((
                format!("https://github.com/{repo}/releases/download/{tag}/{name}"),
                true,
            ))
        }
        _ => bail!("Invalid release request"),
    }
}

fn parse_content_length(raw: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(raw);
    let mut length = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("HTTP/") {
            length = None;
            continue;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
            && let Ok(parsed) = value.trim().parse::<u64>()
            && parsed > 0
        {
            length = Some(parsed);
        }
    }
    length
}

fn compute_speed(samples: &VecDeque<(Instant, u64)>, now: Instant, downloaded: u64, started: Instant) -> u64 {
    if let Some(&(since, bytes)) = samples.front() {
        let dt = now.saturating_duration_since(since).as_secs_f64();
        if dt >= 0.1 {
            return ((downloaded.saturating_sub(bytes)) as f64 / dt).round() as u64;
        }
    }
    let dt = now.saturating_duration_since(started).as_secs_f64();
    if dt >= 0.05 {
        (downloaded as f64 / dt).round() as u64
    } else {
        0
    }
}

pub(crate) fn fetch(
    proxy: &MarketProxy,
    action: &str,
    reply: serde_json::Value,
    opts: FetchOptions<'_>,
) -> std::result::Result<tempfile::TempPath, FetchError> {
    let fail = || FetchError::Failed(FAILED.into());
    if opts.cancel.load(Ordering::Acquire) {
        return Err(FetchError::Cancelled);
    }
    let (url, asset) = endpoint(action, reply).map_err(|_| fail())?;
    let limit: u64 = if asset { 128 << 20 } else { 4 << 20 };
    let timeout = opts
        .timeout_secs
        .clamp(MIN_COMPONENT_DOWNLOAD_TIMEOUT, MAX_COMPONENT_DOWNLOAD_TIMEOUT);
    let stall = timeout.min(60);
    let max_time = if asset { timeout } else { 30 };

    let mut cmd = system_curl().map_err(|_| fail())?;
    let root = Path::new(cmd.get_program())
        .parent()
        .and_then(Path::parent)
        .ok_or_else(fail)?
        .to_owned();
    cmd.env_clear().env("SystemRoot", root);

    let mut config = Zeroizing::new(String::new());
    if let Some((address, bypass)) = proxy.resolve().map_err(|_| fail())? {
        option(&mut config, "proxy", &address).map_err(|_| fail())?;
        option(&mut config, "noproxy", &bypass).map_err(|_| fail())?;
    } else {
        for key in ["HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
    }

    let file = tempfile::NamedTempFile::new().map_err(|_| fail())?;
    let header_dir = if asset {
        Some(tempfile::tempdir().map_err(|_| fail())?)
    } else {
        None
    };
    let header_path = header_dir.as_ref().map(|d| d.path().join("headers.txt"));
    if let Some(path) = &header_path {
        let path_str = path.to_str().ok_or_else(fail)?;
        option(&mut config, "dump-header", path_str).map_err(|_| fail())?;
    }

    cmd.args([
        "-q",
        "--silent",
        "--fail",
        "--globoff",
        "--user-agent",
        "CLI-Manager",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--location",
        "--max-redirs",
        "3",
        "--connect-timeout",
        "20",
    ]);
    if asset {
        cmd.args([
            "--speed-limit",
            "1024",
            "--speed-time",
            &stall.to_string(),
            "--max-time",
            &timeout.to_string(),
        ]);
    } else {
        cmd.args(["--max-time", "30"]);
    }
    let mut child = cmd
        .args([
            "--max-filesize",
            &limit.to_string(),
            "--config",
            "-",
            &url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| fail())?;

    let mut stdin = child.stdin.take().ok_or_else(fail)?;
    let mut stdout = child.stdout.take().ok_or_else(fail)?;
    let mut out_file = file.as_file().try_clone().map_err(|_| fail())?;
    let cancel = opts.cancel;
    let on_progress = opts.on_progress;
    let header_ref = header_path.as_deref();

    let transfer = std::thread::scope(|scope| -> std::result::Result<(u64, Option<u64>, u64), FetchError> {
        let (tx, rx) = mpsc::sync_channel(1);
        scope.spawn(move || {
            let result = (|| -> std::result::Result<(u64, Option<u64>, u64), FetchError> {
                stdin.write_all(config.as_bytes()).map_err(|_| fail())?;
                drop(stdin);
                drop(config);

                let started = Instant::now();
                let mut last_report: Option<Instant> = None;
                let mut samples: VecDeque<(Instant, u64)> = VecDeque::new();
                samples.push_back((started, 0));
                let mut buf = [0u8; 64 * 1024];
                let mut downloaded: u64 = 0;
                let mut total: Option<u64> = None;
                let mut speed_bps: u64 = 0;

                loop {
                    if cancel.load(Ordering::Acquire) {
                        return Err(FetchError::Cancelled);
                    }
                    let n = match stdout.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(_) if cancel.load(Ordering::Acquire) => {
                            return Err(FetchError::Cancelled);
                        }
                        Err(_) => return Err(fail()),
                    };
                    downloaded = downloaded.saturating_add(n as u64);
                    if downloaded > limit {
                        return Err(fail());
                    }
                    out_file.write_all(&buf[..n]).map_err(|_| fail())?;
                    if asset {
                        if total.is_none()
                            && let Some(path) = header_ref
                            && let Ok(raw) = std::fs::read(path)
                        {
                            total = parse_content_length(&raw);
                        }
                        let now = Instant::now();
                        samples.push_back((now, downloaded));
                        while samples.len() > 2
                            && now.saturating_duration_since(samples[1].0) > Duration::from_secs(1)
                        {
                            samples.pop_front();
                        }
                        let should_report = last_report
                            .is_none_or(|prev| now.saturating_duration_since(prev) >= Duration::from_millis(150));
                        if should_report {
                            speed_bps = compute_speed(&samples, now, downloaded, started);
                            on_progress(downloaded, total, speed_bps);
                            last_report = Some(now);
                        }
                    }
                }
                out_file.flush().map_err(|_| fail())?;
                if asset {
                    if total.is_none()
                        && let Some(path) = header_ref
                        && let Ok(raw) = std::fs::read(path)
                    {
                        total = parse_content_length(&raw);
                    }
                    let now = Instant::now();
                    speed_bps = compute_speed(&samples, now, downloaded, started);
                }
                Ok((downloaded, total, speed_bps))
            })();
            let _ = tx.send(result);
        });

        loop {
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                return Err(FetchError::Cancelled);
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(res) => return res,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(fail()),
            }
        }
    });

    if transfer.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(transfer.unwrap_err());
    }
    let (downloaded, total, speed_bps) = transfer.unwrap();
    let status = child.wait().map_err(|_| fail())?;
    if cancel.load(Ordering::Acquire) {
        return Err(FetchError::Cancelled);
    }
    if !status.success() {
        if status.code() == Some(28) {
            return Err(FetchError::Timeout(max_time));
        }
        return Err(fail());
    }
    let actual_len = file.as_file().metadata().map_err(|_| fail())?.len();
    if actual_len > limit {
        return Err(fail());
    }
    if asset {
        on_progress(downloaded, total.or(Some(downloaded)), speed_bps);
    }
    Ok(file.into_temp_path())
}

#[test]
fn github_release_is_scoped_to_the_approved_operation() {
    use serde_json::json;
    let mut r = json!({"service":"githubRelease","repository":"owner/project","asset":null});
    assert!(endpoint("component.check", r.clone()).is_ok());
    assert!(endpoint("component.install", r.clone()).is_err());
    r["asset"] = json!(["v1.0.0", "demo-windows.zip"]);
    assert!(endpoint("component.install", r.clone()).unwrap().1);
    for id in ["component.check", "component.start", "component.uninstall"] {
        assert!(endpoint(id, r.clone()).is_err());
    }
    for repo in [
        "owner/..",
        "../foo",
        "abc/@other",
        "a/b?c",
        "https://other.org/foo",
        "a/b/c",
    ] {
        r["repository"] = json!(repo);
        assert!(endpoint("component.update", r.clone()).is_err());
    }
    r["repository"] = json!("owner/repo");
    r["asset"] = json!(["v1", "../file"]);
    assert!(endpoint("component.install", r.clone()).is_err());
    r["asset"] = json!(["v1", "app.zip"]);
    r["path"] = json!("alternative");
    assert!(endpoint("component.update", r).is_err());
}

#[test]
fn parse_content_length_tracks_final_redirect_response() {
    let redirected = concat!(
        "HTTP/1.1 302 Found\r\n",
        "Content-Length: 123\r\n",
        "Location: https://objects.githubusercontent.com/example.zip\r\n",
        "\r\n",
        "HTTP/2 200\r\n",
        "content-type: application/octet-stream\r\n",
        "CONTENT-LENGTH: 15728640\r\n",
        "\r\n"
    );
    assert_eq!(parse_content_length(redirected.as_bytes()), Some(15_728_640));

    let redirected_without_final_len = concat!(
        "HTTP/1.1 302 Found\r\n",
        "Content-Length: 456\r\n",
        "\r\n",
        "HTTP/2 200\r\n",
        "transfer-encoding: chunked\r\n",
        "\r\n"
    );
    assert_eq!(
        parse_content_length(redirected_without_final_len.as_bytes()),
        None
    );

    assert_eq!(
        parse_content_length(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
        None
    );
    assert_eq!(
        parse_content_length(b"HTTP/1.1 200 OK\r\nContent-Length: abc\r\n\r\n"),
        None
    );
    assert_eq!(parse_content_length(b""), None);
}
