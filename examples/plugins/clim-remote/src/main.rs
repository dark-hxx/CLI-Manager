//! `clim-remote` multi-mode binary:
//! 1. `--agent <cmd> ...`: standalone headless remote agent (no GUI/GPUI).
//! 2. `--clim-component-v2`: host-confirmed detached launcher for `--agent serve`.
//! 3. (default): native `clim-gpui` plugin RPC + `remote.bridge.v1` client engine.
mod agent;
mod client;
mod net_if;
mod panel;
mod tls;
mod user_env;
mod wire;

use serde::Deserialize;
use std::process::{Command, Stdio};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentTicket {
    bind: String,
}

fn spawn_detached_agent(bind: &str) -> Result<(), String> {
    let addr: std::net::SocketAddr = bind
        .parse()
        .map_err(|_| "Invalid bind address".to_owned())?;
    let exe = std::env::current_exe().map_err(|_| "Executable unavailable".to_owned())?;
    let mut cmd = Command::new(exe);
    cmd.args(["--agent", "serve", "--bind", &addr.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS | CREATE_NO_WINDOW
        cmd.creation_flags(0x0000_0200 | 0x0000_0008 | 0x0800_0000);
    }
    cmd.spawn()
        .map_err(|e| format!("Failed to start agent: {e}"))?;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--agent") {
        if let Err(err) = agent::run_cli(&args[1..]) {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
        return;
    }
    match clim_plugin_sdk::component::serve::<ComponentTicket>(|frame| {
        match frame.action.as_str() {
            "component.start" | "component.restart" | "component.listen" => {
                spawn_detached_agent(&frame.request.bind)
            }
            _ => Err("Unsupported component action".into()),
        }
    }) {
        Ok(true) => return,
        Ok(false) => {}
        Err(err) => {
            eprintln!("component error: {err:#}");
            std::process::exit(1);
        }
    }

    user_env::mark_hosted();
    let storage = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let embedded = match agent::embedded::EmbeddedAgent::start_auto(&storage) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("embedded agent init error: {err:#}");
            std::process::exit(1);
        }
    };
    let engine = match client::ClientEngine::load(&storage) {
        Ok(e) => e,
        Err(err) => {
            eprintln!("client init error: {err:#}");
            std::process::exit(1);
        }
    };
    engine.attach_agent(embedded.clone());
    client::spawn_bridge_thread(engine.clone());

    if let Err(err) = clim_plugin_sdk::serve_plugin(
        "fardock.clim-remote",
        env!("CARGO_PKG_VERSION"),
        panel::RemotePanel::new(engine, embedded),
    ) {
        eprintln!("plugin error: {err:#}");
        std::process::exit(1);
    }
}
