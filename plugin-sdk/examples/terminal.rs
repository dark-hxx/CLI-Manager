//! A tiny interactive console: no shell, child process, network or host files.
use clim_plugin_sdk::terminal::{self, Event};
use std::io;

const HELP: &str = "Commands: help, echo TEXT, size, exit";
const PROMPT: &str = "\r\nconsole> ";

fn main() -> io::Result<()> {
    let Some(request) = terminal::launch()? else {
        return clim_plugin_sdk::serve("demo.hello", env!("CARGO_PKG_VERSION"), |_, _| HELP.into());
    };
    if request.command != "console" {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut size = request.size;
    let (mut rx, mut tx) = request.accept()?;
    tx.output(format!("\x1b[32mPlugin console\x1b[0m  {HELP}{PROMPT}"))?;
    let mut line = Vec::new();
    let mut cr = false;
    loop {
        match rx.recv()? {
            Event::Resize(next) => size = next,
            Event::Detach => return Ok(()),
            Event::Terminate => return tx.exit(0),
            Event::Input(bytes) => {
                let mut reply = Vec::new();
                for key in bytes {
                    let crlf = cr && key == b'\n';
                    cr = key == b'\r';
                    match key {
                        b'\n' if crlf => continue,
                        b'\r' | b'\n' => {
                            reply.extend_from_slice(b"\r\n");
                            let command = String::from_utf8_lossy(&line);
                            match command.as_ref() {
                                "exit" => {
                                    tx.output(reply)?;
                                    return tx.exit(0);
                                }
                                "size" => {
                                    reply.extend(format!("{}x{}", size.cols, size.rows).bytes())
                                }
                                "help" => reply.extend_from_slice(HELP.as_bytes()),
                                "" => (),
                                other => reply.extend_from_slice(
                                    other
                                        .strip_prefix("echo ")
                                        .unwrap_or("Unknown command")
                                        .as_bytes(),
                                ),
                            }
                            line.clear();
                            reply.extend_from_slice(PROMPT.as_bytes());
                        }
                        3 => {
                            line.clear();
                            reply.extend_from_slice(b"^C");
                            reply.extend_from_slice(PROMPT.as_bytes());
                        }
                        8 | 127 if !line.is_empty() => {
                            while line.pop().is_some_and(|b| b & 0xc0 == 0x80) {}
                            reply.extend_from_slice(b"\r\x1b[2Kconsole> ");
                            reply.extend_from_slice(&line);
                        }
                        32..=126 | 128..=255 if line.len() < 4096 => {
                            line.push(key);
                            reply.push(key);
                        }
                        _ => (),
                    }
                }
                tx.output(reply)?;
            }
        }
    }
}
