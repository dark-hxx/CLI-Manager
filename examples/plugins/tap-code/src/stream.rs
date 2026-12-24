//! Tap Code Core stream v1. Only the output cursor survives a reconnect.
use anyhow::{Result, anyhow, ensure};
use clim_plugin_sdk::terminal::{Event, Launch, Size, Writer};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{self, ErrorKind},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tungstenite::{
    Message, WebSocket, client_tls_with_config, protocol::WebSocketConfig, stream::MaybeTlsStream,
};
use url::Url;

use crate::Client;

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
const CONNECT: Duration = Duration::from_secs(3);
const CHUNK: usize = 65536 - 5;

fn endpoint(base: &str, id: &str) -> Result<Url> {
    let mut url = Url::parse(&crate::core::address(base)?)?;
    crate::core::key(&json!(id))?;
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme)
        .map_err(|_| anyhow!("invalid scheme"))?;
    url.path_segments_mut()
        .map_err(|_| anyhow!("invalid endpoint"))?
        .pop_if_empty()
        .extend(["api", "v1", "sessions", id, "stream"]);
    Ok(url)
}

// Windows process status may be an unsigned DWORD (e.g. 0xc000013a).
fn exit_code(value: &Value) -> Option<i32> {
    let n = value.as_i64()?;
    i32::try_from(n)
        .ok()
        .or_else(|| u32::try_from(n).ok().map(|code| code as i32))
}

fn connect(url: &Url) -> Result<Socket> {
    // Single upgrade only: never forward the first auth frame to a redirect.
    let stream = url
        .socket_addrs(|| None)?
        .into_iter()
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, CONNECT).ok())
        .ok_or_else(|| anyhow!("stream unavailable"))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(CONNECT))?;
    stream.set_write_timeout(Some(CONNECT))?;
    let poll = stream.try_clone()?;
    let config = WebSocketConfig::default()
        .max_frame_size(Some(1 << 20))
        .max_message_size(Some(1 << 20))
        .max_write_buffer_size(1 << 20);
    let (socket, _) = client_tls_with_config(url.as_str(), stream, Some(config), None)
        .map_err(|_| anyhow!("stream upgrade failed"))?;
    poll.set_read_timeout(Some(Duration::from_millis(15)))?;
    Ok(socket)
}

fn send(socket: &mut Socket, value: Value) -> Result<()> {
    socket
        .send(Message::text(value.to_string()))
        .map_err(|_| anyhow!("stream send failed"))
}

fn view(size: Size) -> Value {
    json!({"type":"view","active":true,"cols":size.cols.min(500),"rows":size.rows.min(300)})
}

#[derive(Default)]
struct Inputs {
    last: u32,
    pending: VecDeque<(u32, Instant)>,
}

impl Inputs {
    fn frame(&mut self, chunk: &[u8]) -> Result<Message> {
        self.last = self
            .last
            .checked_add(1)
            .ok_or_else(|| anyhow!("input sequence exhausted"))?;
        let mut bytes = Vec::with_capacity(chunk.len() + 5);
        bytes.push(1);
        bytes.extend(self.last.to_be_bytes());
        bytes.extend_from_slice(chunk);
        self.pending.push_back((self.last, Instant::now()));
        Ok(Message::binary(bytes))
    }

    fn acknowledge(&mut self, id: &Value) -> Result<()> {
        let id = id.as_u64().ok_or_else(|| anyhow!("invalid input reply"))?;
        ensure!(
            self.pending
                .front()
                .is_some_and(|(expected, _)| id == u64::from(*expected)),
            "unexpected input reply"
        );
        self.pending.pop_front();
        Ok(())
    }
}

fn output(
    cursor: &mut u64,
    frame: &[u8],
    write: impl FnOnce(&[u8]) -> io::Result<()>,
) -> Result<()> {
    ensure!(frame.len() >= 9 && frame[0] == 0x11, "invalid output");
    let seq = u64::from_be_bytes(frame[1..9].try_into()?);
    if seq > *cursor {
        write(&frame[9..])?;
        *cursor = seq;
    }
    Ok(())
}

enum End {
    Detach,
    Exit(i32),
    Rejected,
}

struct Terminal {
    writer: Writer<io::Stdout>,
    events: Receiver<Result<(u64, Event)>>,
    // Odd generations can write. Discard keys queued under an earlier grant,
    // even if ownership has since returned to this window.
    epoch: Arc<AtomicU64>,
    size: Size,
    cursor: u64,
    page: String,
    takeover: bool,
    observe: bool,
}

impl Terminal {
    fn control(&mut self, writable: bool) -> io::Result<()> {
        if (self.epoch.load(Ordering::Acquire) % 2 == 1) != writable {
            self.epoch.fetch_add(1, Ordering::AcqRel);
            self.writer.set_writable(writable)?;
        }
        Ok(())
    }

    fn pump(
        &mut self,
        socket: &mut Socket,
        inputs: &mut Inputs,
        attached: bool,
    ) -> Result<Option<End>> {
        // Each SDK input may span two Core frames. Apply backpressure rather
        // than accepting an unbounded paste or starving the receive side.
        for _ in 0..8 {
            if inputs.pending.len() >= 63 {
                break;
            }
            let (epoch, event) = match self.events.try_recv() {
                Ok(Ok(pair)) => pair,
                Ok(Err(_)) => return Ok(Some(End::Rejected)),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(Some(End::Detach)),
            };
            match event {
                Event::Resize(size) => {
                    self.size = size;
                    if attached && !self.observe {
                        send(socket, view(size))?;
                    }
                }
                Event::Input(bytes) => {
                    if epoch % 2 == 1 && self.epoch.load(Ordering::Acquire) == epoch {
                        for chunk in bytes.chunks(CHUNK) {
                            socket
                                .send(inputs.frame(chunk)?)
                                .map_err(|_| anyhow!("input interrupted"))?;
                        }
                    }
                }
                Event::Detach | Event::Terminate => return Ok(Some(End::Detach)),
            }
        }
        Ok(None)
    }

    fn stream(&mut self, url: &Url, token: &str, inputs: &mut Inputs) -> Result<End> {
        let mut socket = connect(url)?;
        send(
            &mut socket,
            json!({"type":"auth","token":token,"after":self.cursor,
            "client":"FarDock GPUI","page":self.page}),
        )?;
        let mut attached = false;
        let mut alive = Instant::now();
        loop {
            ensure!(
                alive.elapsed() < Duration::from_secs(10),
                "stream timed out"
            );
            ensure!(
                inputs
                    .pending
                    .front()
                    .is_none_or(|(_, since)| since.elapsed() < Duration::from_secs(5)),
                "input confirmation timed out"
            );
            if let Some(end) = self.pump(&mut socket, inputs, attached)? {
                let _ = socket.close(None);
                return Ok(end);
            }
            let msg = match socket.read() {
                Ok(msg) => msg,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
                {
                    continue;
                }
                Err(_) => anyhow::bail!("stream disconnected"),
            };
            alive = Instant::now();
            let text = match msg {
                Message::Text(text) => text,
                Message::Binary(frame) if attached => {
                    output(&mut self.cursor, &frame, |bytes| self.writer.output(bytes))?;
                    continue;
                }
                Message::Ping(_) => {
                    socket.flush().map_err(|_| anyhow!("heartbeat failed"))?;
                    continue;
                }
                Message::Pong(_) => continue,
                _ => anyhow::bail!("stream closed"),
            };
            let reply: Value = serde_json::from_str(&text)?;
            match reply["type"].as_str().unwrap_or_default() {
                "attached" if !attached => {
                    attached = true;
                    if !self.observe {
                        let claim = if std::mem::take(&mut self.takeover) {
                            "takeover"
                        } else {
                            "acquire"
                        };
                        send(&mut socket, json!({"type":claim}))?;
                        send(&mut socket, view(self.size))?;
                    }
                    send(&mut socket, json!({"type":"presence","active":true}))?;
                }
                "error" => match reply["code"].as_str().unwrap_or_default() {
                    "busy" => anyhow::bail!("stream busy"),
                    "unauthorized" | "server_unauthorized" | "kicked" | "not_found" => {
                        return Ok(End::Rejected);
                    }
                    _ if attached && reply["id"].is_number() => {
                        inputs.acknowledge(&reply["id"])?;
                        self.writer
                            .output("\r\n[Tap Code] Input rejected; not resent.\r\n")?;
                    }
                    _ => return Ok(End::Rejected),
                },
                _ if !attached => return Ok(End::Rejected),
                "gap" => {
                    let before = std::mem::take(&mut self.cursor);
                    self.writer
                        .output("\x1bc\x1b[3J[Tap Code] Earlier output unavailable.\r\n")?;
                    ensure!(
                        before <= reply["latest"].as_u64().unwrap_or_default(),
                        "cursor reset"
                    );
                }
                "control" => self.control(!self.observe && reply["mine"] == true)?,
                "input_ack" => inputs.acknowledge(&reply["id"])?,
                "resync_required" => anyhow::bail!("resync required"),
                "status" if reply["status"] != "running" => {
                    return Ok(match exit_code(&reply["exitCode"]) {
                        Some(code) => End::Exit(code),
                        None => End::Detach,
                    });
                }
                _ => {}
            }
        }
    }
}

pub fn run(client: &Client, id: &str, launch: Launch, takeover: bool) -> Result<()> {
    let url = endpoint(&client.base, id)?;
    let size = launch.size;
    let observe = launch.command == "attach";
    let (mut reader, mut writer) = launch.accept()?;
    writer.set_writable(false)?;
    let (tx, events) = mpsc::sync_channel(8);
    let epoch = Arc::new(AtomicU64::new(0));
    let grant = epoch.clone();
    let closer = client.clone();
    let session = id.to_owned();
    std::thread::spawn(move || {
        while let Ok(event) = reader.recv() {
            let done = matches!(event, Event::Detach | Event::Terminate);
            // Host shutdown has a short deadline. Don't wait for the socket
            // to reconnect before acting on the user's explicit T frame.
            let lease = grant.load(Ordering::Acquire);
            let result = if event == Event::Terminate && lease % 2 == 1 && !observe {
                closer.terminate(&session)
            } else {
                Ok(())
            };
            if tx.send(result.map(|()| (lease, event))).is_err() || done {
                break;
            }
        }
    });
    let page = format!(
        "fd-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let mut terminal = Terminal {
        writer,
        events,
        epoch,
        size,
        cursor: 0,
        page,
        takeover,
        observe,
    };
    let mut attempts = 0;
    loop {
        let start = Instant::now();
        let mut inputs = Inputs::default();
        let result = terminal.stream(&url, &client.token, &mut inputs);
        terminal.control(false)?;
        match result {
            Ok(End::Exit(code)) => return Ok(terminal.writer.exit(code)?),
            Ok(End::Detach) => return Ok(()),
            Ok(End::Rejected) => {
                terminal
                    .writer
                    .output("\r\n[Tap Code] Access revoked or session unavailable.\r\n")?;
                anyhow::bail!("stream rejected")
            }
            Err(_) => {}
        }
        if !inputs.pending.is_empty() {
            terminal
                .writer
                .output("\r\n[Tap Code] Unconfirmed input; not resent.\r\n")?;
        }
        if start.elapsed() > Duration::from_secs(30) {
            attempts = 0;
        }
        if attempts == 5 {
            terminal
                .writer
                .output("\r\n[Tap Code] Connection lost. Reopen to reconnect.\r\n")?;
            anyhow::bail!("stream retries exhausted");
        }
        let until = Instant::now() + Duration::from_millis(200 << attempts);
        attempts += 1;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match terminal.events.recv_timeout(left) {
                Ok(Err(_)) => anyhow::bail!("termination failed"),
                Ok(Ok((_, Event::Detach | Event::Terminate)))
                | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(Ok((_, Event::Resize(size)))) => terminal.size = size,
                Ok(Ok((_, Event::Input(_)))) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_restricts_plaintext_and_session_path() {
        for (base, url) in [
            ("http://127.0.0.1:5189", "ws://127.0.0.1:5189"),
            ("http://[::1]:5189/", "ws://[::1]:5189"),
            ("https://example.test", "wss://example.test"),
        ] {
            assert_eq!(
                endpoint(base, "id-1").unwrap().as_str(),
                format!("{url}/api/v1/sessions/id-1/stream")
            );
        }
        for base in [
            "http://example.test",
            "https://user@host",
            "http://127.0.0.1/?token=private",
        ] {
            assert!(endpoint(base, "id").is_err());
        }
        assert!(endpoint("http://127.0.0.1", "../other").is_err());
        assert_eq!(
            view(Size {
                cols: 640,
                rows: 350
            }),
            json!({"type":"view","active":true,"cols":500,"rows":300})
        );
    }

    #[test]
    fn exit_code_preserves_native_bits() {
        assert_eq!(exit_code(&json!(3221225786_u32)), Some(-1073741510));
        assert_eq!(exit_code(&json!(-1)), Some(-1));
        assert_eq!(exit_code(&json!(4294967296_u64)), None);
        assert_eq!(exit_code(&Value::Null), None);
    }

    #[test]
    fn max_paste_split_and_ack_in_order() {
        let mut pending = Inputs::default();
        let data = vec![0xff; 65536];
        for (pos, part) in data.chunks(CHUNK).enumerate() {
            let frame = pending.frame(part).unwrap().into_data();
            assert!(frame.len() <= 65536);
            assert_eq!(&frame[..5], &[1, 0, 0, 0, pos as u8 + 1]);
            assert_eq!(&frame[5..], part);
        }
        assert!(pending.acknowledge(&json!(2)).is_err());
        pending.acknowledge(&json!(1)).unwrap();
        pending.acknowledge(&json!(2)).unwrap();
        assert!(pending.pending.is_empty());
    }

    #[test]
    fn output_cursor_ignores_duplicates_only_after_successful_delivery() {
        let frame = b"\x11\0\0\0\0\0\0\x01\x02payload";
        let mut cursor = 0;
        assert!(output(&mut cursor, frame, |_| Err(ErrorKind::BrokenPipe.into())).is_err());
        assert_eq!(cursor, 0);
        output(&mut cursor, frame, |bytes| {
            assert_eq!(bytes, b"payload");
            Ok(())
        })
        .unwrap();
        assert_eq!(cursor, 258);
        output(&mut cursor, frame, |_| panic!("replayed output")).unwrap();
        assert!(output(&mut cursor, &frame[..8], |_| Ok(())).is_err());
    }
}
