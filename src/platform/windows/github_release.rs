//! One bounded HTTPS transfer, only after an explicit package action.
//! The plugin chooses and verifies a release. It cannot supply URLs or output paths.
use crate::{
    connections::MarketProxy,
    platform::curl::{option, system_curl},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{io::Write, path::Path, process::Stdio};
use zeroize::Zeroizing;

const FAILED: &str = "下载失败，请检查网络或全局代理 / Check network or global proxy";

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

pub(crate) fn fetch(
    proxy: &MarketProxy,
    action: &str,
    reply: serde_json::Value,
) -> Result<tempfile::TempPath> {
    let (url, asset) = endpoint(action, reply)?;
    let limit: u64 = if asset { 128 << 20 } else { 4 << 20 };
    let mut cmd = system_curl()?;
    let root = Path::new(cmd.get_program())
        .parent()
        .and_then(Path::parent)
        .context(FAILED)?
        .to_owned();
    cmd.env_clear().env("SystemRoot", root);
    let mut config = Zeroizing::new(String::new());
    if let Some((address, bypass)) = proxy.resolve()? {
        option(&mut config, "proxy", &address)?;
        option(&mut config, "noproxy", &bypass)?;
    } else {
        for key in ["HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
    }
    let file = tempfile::NamedTempFile::new()?;
    let mut child = cmd
        .args([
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
            "12",
            "--max-time",
            if asset { "240" } else { "25" },
            "--max-filesize",
            &limit.to_string(),
            "--config",
            "-",
            &url,
        ])
        .stdin(Stdio::piped())
        .stdout(file.as_file().try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context(FAILED)?;
    let send = child
        .stdin
        .take()
        .context(FAILED)?
        .write_all(config.as_bytes());
    drop(config);
    let status = child.wait().context(FAILED)?;
    ensure!(status.success() && send.is_ok(), FAILED);
    ensure!(file.as_file().metadata()?.len() <= limit, FAILED);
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
