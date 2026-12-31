//! 无头 Agent 命令行（`serve`、`pair`、`projects`、`devices`、`sessions`、`hooks`、`hook-callback`）。
use super::{AgentState, admin_ipc, default_data_dir, devices, hooks, projects, serve_on_listener};
use crate::wire;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
};
use tokio::net::TcpListener;

pub fn run_cli(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).context(
        "missing --agent subcommand (serve|pair|projects|devices|sessions|hooks|hook-callback)",
    )?;
    let rest = &args[1..];
    let data_dir = flag_value(rest, "--data-dir")
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir);

    match sub {
        "serve" => {
            let bind_str = flag_value(rest, "--bind")
                .context("--bind <ip:port> is required (refusing implicit listen)")?;
            let bind_addr: SocketAddr = bind_str.parse().context("invalid --bind address")?;
            if bind_addr.ip().is_unspecified() {
                eprintln!(
                    "WARNING: binding to {bind_addr} exposes TLS 1.3 mTLS listener on all network interfaces."
                );
            }
            let admin_ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            let state = AgentState::load(&data_dir, bind_addr)?;
            let admin_state = state.clone();
            let admin_dir = data_dir.clone();
            let admin_ep_bg = admin_ep.clone();
            std::thread::Builder::new()
                .name("agent-admin-ipc".into())
                .spawn(move || {
                    let _ = admin_ipc::serve(&admin_dir, &admin_ep_bg, move |req| {
                        admin_state.handle_admin(req)
                    });
                })?;

            eprintln!(
                "clim-remote agent listening on {bind_addr} (id={}, fp={})",
                state.host_id,
                state.identity.fingerprint_short()
            );
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move {
                let listener = TcpListener::bind(bind_addr).await?;
                serve_on_listener(state, listener).await
            })
        }
        "pair" => {
            let ttl = flag_value(rest, "--ttl")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(120);
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            let resp = admin_ipc::send_request(&ep, "pair", json!({ "ttl": ttl }))
                .context("Agent 未运行 / Agent not running")?;
            ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
            let v = resp.result.unwrap_or(Value::Null);
            let uri = v["uri"].as_str().unwrap_or("");
            println!("Code:        {}", v["code"].as_str().unwrap_or(""));
            println!("Address:     {}", v["addr"].as_str().unwrap_or(""));
            println!("Fingerprint: {}", v["fingerprint"].as_str().unwrap_or(""));
            println!("URI:         {uri}");
            if let Ok(qr) = wire::render_ascii_qr(uri) {
                print!("\n{qr}");
            }
            Ok(())
        }
        "projects" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    if let Ok(resp) = admin_ipc::send_request(&ep, "projects.list", json!({})) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let store = projects::ProjectStore::load(&data_dir)?;
                        let rows: Value = store.list().iter().map(projects::redacted).collect();
                        println!("{}", serde_json::to_string_pretty(&rows)?);
                    }
                    Ok(())
                }
                "add" => {
                    let dir = rest.get(1).context("missing project directory")?;
                    let name = flag_value(&rest[2..], "--name");
                    let allow_root = rest[2..].iter().any(|s| s == "--allow-root");
                    if let Ok(resp) = admin_ipc::send_request(
                        &ep,
                        "projects.add",
                        json!({"dir": dir, "name": name, "allowRoot": allow_root}),
                    ) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = projects::ProjectStore::load(&data_dir)?;
                        let added = store.add(Path::new(dir), name, allow_root)?;
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&projects::redacted(&added))?
                        );
                    }
                    Ok(())
                }
                "remove" => {
                    let id = rest.get(1).context("missing project id")?;
                    if let Ok(resp) =
                        admin_ipc::send_request(&ep, "projects.remove", json!({"id": id}))
                    {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = projects::ProjectStore::load(&data_dir)?;
                        ensure!(store.remove(id)?, "project not found: {id}");
                        println!("{{\"removed\":\"{id}\"}}");
                    }
                    Ok(())
                }
                other => bail!("unknown projects action: {other}"),
            }
        }
        "devices" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    if let Ok(resp) = admin_ipc::send_request(&ep, "devices.list", json!({})) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let store = devices::DeviceStore::load(&data_dir)?;
                        println!("{}", serde_json::to_string_pretty(store.list())?);
                    }
                    Ok(())
                }
                "revoke" => {
                    let id = rest.get(1).context("missing device id")?;
                    if let Ok(resp) =
                        admin_ipc::send_request(&ep, "devices.revoke", json!({"id": id}))
                    {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = devices::DeviceStore::load(&data_dir)?;
                        ensure!(store.revoke(id)?, "device not found: {id}");
                        println!("{{\"revoked\":\"{id}\"}}");
                    }
                    Ok(())
                }
                other => bail!("unknown devices action: {other}"),
            }
        }
        "sessions" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    let resp = admin_ipc::send_request(&ep, "sessions.list", json!({}))
                        .context("Agent 未运行 / Agent not running")?;
                    ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                    println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    Ok(())
                }
                "kill" => {
                    let id = rest.get(1).context("missing session id")?;
                    let resp = admin_ipc::send_request(&ep, "sessions.kill", json!({"id": id}))
                        .context("Agent 未运行 / Agent not running")?;
                    ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                    println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    Ok(())
                }
                other => bail!("unknown sessions action: {other}"),
            }
        }
        "hooks" => {
            let mut pos = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--data-dir" {
                    i += 2;
                    continue;
                }
                if !rest[i].starts_with("--") {
                    pos.push(rest[i].as_str());
                }
                i += 1;
            }
            let action = pos.first().copied().unwrap_or("status");
            let yes = rest.iter().any(|s| s == "--yes");
            let exe = std::env::current_exe()?;
            match action {
                "status" => {
                    let tools: &[&str] = match pos.get(1).copied() {
                        Some(t) => std::slice::from_ref(match t {
                            "claude" => &"claude",
                            "codex" => &"codex",
                            "agy" => &"agy",
                            other => bail!("unsupported hook tool: {other}"),
                        }),
                        None => &["claude", "codex", "agy"],
                    };
                    for tool in tools {
                        let (path, installed) = hooks::hook_status(tool)?;
                        println!(
                            "{tool}: {} ({})",
                            if installed { "installed" } else { "absent" },
                            path.display()
                        );
                    }
                    Ok(())
                }
                "install" => {
                    let tool = pos
                        .get(1)
                        .copied()
                        .context("missing tool (claude|codex|agy)")?;
                    println!("{}", hooks::plan_install(tool, &exe, yes)?);
                    Ok(())
                }
                "remove" => {
                    let tool = pos
                        .get(1)
                        .copied()
                        .context("missing tool (claude|codex|agy)")?;
                    println!("{}", hooks::plan_remove(tool, yes)?);
                    Ok(())
                }
                other => bail!("unknown hooks action: {other}"),
            }
        }
        "hook-callback" => {
            let tool = rest.first().map(String::as_str).context("missing tool")?;
            let Some(token) = std::env::var(hooks::ENV_HOOK_CHANNEL)
                .ok()
                .filter(|s| !s.is_empty())
            else {
                return Ok(());
            };
            let Some(admin_ep) = std::env::var(hooks::ENV_ADMIN_IPC)
                .ok()
                .filter(|s| !s.is_empty())
            else {
                return Ok(());
            };
            let mut raw = Vec::new();
            std::io::stdin()
                .take(16 * 1024 * 1024)
                .read_to_end(&mut raw)?;
            if let Ok((kind, parent, switched, sent_ms)) = hooks::parse_hook_stdin(tool, &raw) {
                let _ = admin_ipc::send_request(
                    &admin_ep,
                    "hook.deliver",
                    json!({
                        "token": token,
                        "tool": tool,
                        "kind": kind,
                        "parent": parent,
                        "switched": switched,
                        "sentMs": sent_ms,
                    }),
                );
            }
            Ok(())
        }
        other => bail!("unknown --agent subcommand: {other}"),
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}
