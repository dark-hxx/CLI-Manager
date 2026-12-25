//! Compile with `rustc --edition=2024 main.rs`. v1 sidecars must exit on stdin EOF.
//! This dependency-free demo reads only the host's compact v1 frames (ASCII
//! identifiers and semver). Use a JSON library for arbitrary RPC payloads.
use std::io::{self, BufRead, Read, Write};

pub fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut initialized = false;
    loop {
        let mut line = String::new();
        input.by_ref().take(65536).read_line(&mut line)?;
        if !line.ends_with('\n') || !line.contains(r#""jsonrpc":"2.0""#) {
            return Ok(());
        }
        let Some((header, params)) = line.split_once(r#""params":"#) else {
            return Ok(());
        };
        let Some(id) = header
            .split_once(r#""id":"#)
            .and_then(|(_, rest)| rest.split(',').next()?.parse::<u64>().ok())
        else {
            return Ok(());
        };
        let Some(method) = header
            .split_once(r#""method":""#)
            .and_then(|(_, rest)| rest.split('"').next())
        else {
            return Ok(());
        };
        let result = match method {
            "initialize" if !initialized => {
                let Some(version) = params
                    .split_once(r#""version":""#)
                    .and_then(|(_, rest)| rest.split('"').next())
                else {
                    return Ok(());
                };
                if version.is_empty()
                    || !version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
                {
                    return Ok(());
                }
                initialized = true;
                format!(r#"{{"apiVersion":1,"id":"example.hello","version":"{version}"}}"#)
            }
            "executeCommand" if initialized && params.contains(r#""command":"greet""#) => {
                if params.contains(r#""compact":true"#) {
                    r#""Hello!""#.to_string()
                } else {
                    r#""Hello from the native plugin process!""#.to_string()
                }
            }
            "ping" if initialized => r#""pong""#.to_string(),
            "shutdown" if initialized => "null".to_string(),
            _ => return Ok(()),
        };
        writeln!(output, r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#)?;
        output.flush()?;
        if method == "shutdown" {
            return Ok(());
        }
    }
}
