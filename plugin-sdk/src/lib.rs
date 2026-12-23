//! Native CLI-Manager v1 sidecar. stdout is exclusively for framed JSON-RPC.
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

pub type Settings = std::collections::BTreeMap<String, bool>;
const MAX_FRAME: u64 = 65536;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    jsonrpc: String,
    method: String,
    params: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    command: String,
    settings: Settings,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid CLI-Manager v1 message")
}

fn valid_result(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 360
        && !s.chars().any(|c| c.is_control() ||
            matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// Handle a single host connection until shutdown or EOF. The command callback runs
/// synchronously and should return a short, single-line message within five seconds.
pub fn serve(
    id: &str,
    version: &str,
    handler: impl FnMut(&str, &Settings) -> String,
) -> io::Result<()> {
    session(
        io::stdin().lock(),
        io::stdout().lock(),
        id,
        version,
        handler,
    )
}

fn session(
    mut input: impl BufRead,
    mut output: impl Write,
    id: &str,
    version: &str,
    mut handler: impl FnMut(&str, &Settings) -> String,
) -> io::Result<()> {
    let identity = json!({"apiVersion":1,"id":id,"version":version});
    let mut initialized = false;
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if input
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut frame)?
            == 0
        {
            return Ok(());
        }
        if frame.len() as u64 > MAX_FRAME || frame.last() != Some(&b'\n') {
            return Err(invalid());
        }
        let request: Request = serde_json::from_slice(&frame)?;
        if request.jsonrpc != "2.0" {
            return Err(invalid());
        }
        let result = match request.method.as_str() {
            "initialize" if !initialized && request.params == identity => {
                initialized = true;
                identity.clone()
            }
            "ping" if initialized && request.params == json!({}) => json!("pong"),
            "executeCommand" if initialized => {
                let cmd: Command = serde_json::from_value(request.params)?;
                let text = handler(&cmd.command, &cmd.settings);
                if !valid_result(&text) {
                    return Err(invalid());
                }
                Value::String(text)
            }
            "shutdown" if initialized && request.params == json!({}) => Value::Null,
            _ => return Err(invalid()),
        };
        let reply = json!({"jsonrpc":"2.0","id":request.id,"result":result});
        let mut bytes = serde_json::to_vec(&reply)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_FRAME {
            return Err(invalid());
        }
        output.write_all(&bytes)?;
        output.flush()?;
        if request.method == "shutdown" {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(methods: &[(&str, Value)]) -> io::Result<Vec<Value>> {
        let mut input = Vec::new();
        let mut out = Vec::new();
        for (id, (method, params)) in methods.iter().enumerate() {
            let request = json!({"method":method,"params":params,"id":id+1,"jsonrpc":"2.0"});
            serde_json::to_writer(&mut input, &request)?;
            input.push(b'\n');
        }
        session(
            input.as_slice(),
            &mut out,
            "demo.test",
            "0.1.0",
            |cmd, settings| {
                if settings.get("compact") == Some(&true) {
                    format!("Hi {cmd}")
                } else {
                    cmd.into()
                }
            },
        )?;
        out.lines()
            .map(|s| Ok(serde_json::from_str(&s?)?))
            .collect()
    }

    fn init() -> (&'static str, Value) {
        (
            "initialize",
            json!({"apiVersion":1,"id":"demo.test","version":"0.1.0"}),
        )
    }

    #[test]
    fn handshakes_routes_commands_and_stops() {
        let values = run(&[
            init(),
            ("ping", json!({})),
            (
                "executeCommand",
                json!({"command":"Hello","settings":{"compact":true}}),
            ),
            ("shutdown", json!({})),
            ("ping", json!({})),
        ])
        .unwrap();
        assert_eq!(values.len(), 4);
        assert_eq!(values[0]["result"], init().1);
        assert_eq!(values[1]["result"], "pong");
        assert_eq!(
            values[2],
            json!({"jsonrpc":"2.0","id":3,"result":"Hi Hello"})
        );
        assert!(values[3]["result"].is_null());
        assert!(run(&[]).unwrap().is_empty());
    }

    #[test]
    fn rejects_bad_state_or_unusable_results() {
        for bad in [
            vec![("ping", json!({}))],
            vec![("initialize", json!({"apiVersion":2}))],
            vec![init(), init()],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x","settings":{"bad":1}}),
                ),
            ],
            vec![
                init(),
                ("executeCommand", json!({"command":"a\nb","settings":{}})),
            ],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x".repeat(361),"settings":{}}),
                ),
            ],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x".repeat(70000),"settings":{}}),
                ),
            ],
        ] {
            assert!(run(&bad).is_err());
        }
    }
}
