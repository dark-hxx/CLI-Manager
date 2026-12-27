use clim_plugin_sdk::{Fields, Panel, Plugin, Reply};
use std::io;

struct Runtime;

impl Plugin for Runtime {
    fn command(&mut self, id: &str, _: &Fields) -> io::Result<Reply> {
        if id != "open" {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Reply::Panel(Panel {
            title: "Runtime".into(),
            body: format!(
                "{} · {} · PID {}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                std::process::id()
            ),
            qr: None,
            actions: vec![],
        }))
    }
}

fn main() -> io::Result<()> {
    clim_plugin_sdk::serve_plugin("demo.hello", env!("CARGO_PKG_VERSION"), Runtime)
}
