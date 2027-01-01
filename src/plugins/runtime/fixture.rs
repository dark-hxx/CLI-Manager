//! Built as a separate process by runtime/tests.rs, never included in the application.
#[path = "../../../examples/plugins/hello/main.rs"]
mod hello;
use std::{
    fs,
    io::{self, Read, Write},
    process::Command,
    thread,
    time::Duration,
};

fn frame() -> io::Result<()> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(())
}

fn response(id: u64, result: &str) -> io::Result<()> {
    println!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#);
    io::stdout().flush()
}

fn terminal() -> io::Result<()> {
    let mut args = std::env::args().skip(2);
    let command = args.next().unwrap();
    assert_eq!(args.collect::<Vec<_>>(), ["100", "32"]);
    let mut out = io::stdout().lock();
    if command == "malformed" {
        out.write_all(b"C\0\0\0\0")?;
        return out.flush();
    }
    let lock = fs::File::create(format!("{command}.lock"))?;
    lock.lock()?;
    out.write_all(b"H\0\0\0\0")?;
    out.flush()?;
    if command == "control" {
        out.write_all(b"C\0\0\0\x01\0")?;
        out.flush()?;
        let mut packet = [0; 9];
        io::stdin().read_exact(&mut packet)?;
        assert_eq!(&packet, b"R\0\0\0\x04\0\x50\0\x18");
        out.write_all(b"C\0\0\0\x01\x01")?;
        out.flush()?;
        io::stdin().read_exact(&mut packet[..6])?;
        assert_eq!(&packet[..6], b"I\0\0\0\x01y");
        return out
            .write_all(b"X\0\0\0\x04\0\0\0\x07")
            .and_then(|_| out.flush());
    }
    if command == "interrupted" {
        std::process::exit(9);
    }
    if command == "blocked" {
        // Neither read stdin nor let stdout drain. Reaping cannot rely on pipe I/O.
        for _ in 0..1024 {
            out.write_all(b"O\0\x01\0\0")?;
            out.write_all(&[42; 65536])?;
        }
        thread::sleep(Duration::from_secs(30));
    } else {
        let mut header = [0; 5];
        io::stdin().read_exact(&mut header)?;
        assert_eq!(header, [b'D', 0, 0, 0, 0]);
        fs::write("detached", "ok")?;
    }
    Ok(())
}

fn b_connect(ep: &str) -> io::Result<fs::File> {
    #[cfg(windows)]
    {
        fs::OpenOptions::new().read(true).write(true).open(ep)
    }
    #[cfg(not(windows))]
    {
        let _ = ep;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unix uses UnixStream",
        ))
    }
}

fn b_write(
    w: &mut impl Write,
    stream_id: u32,
    kind: u8,
    flags: u8,
    payload: &[u8],
) -> io::Result<()> {
    let mut hdr = [0u8; 12];
    hdr[0..4].copy_from_slice(&stream_id.to_be_bytes());
    hdr[4] = kind;
    hdr[5] = flags;
    hdr[8..12].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    w.write_all(&hdr)?;
    if !payload.is_empty() {
        w.write_all(payload)?;
    }
    w.flush()
}

fn b_read(r: &mut impl Read) -> io::Result<(u32, u8, u8, Vec<u8>)> {
    let mut hdr = [0u8; 12];
    r.read_exact(&mut hdr)?;
    let stream_id = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let kind = hdr[4];
    let flags = hdr[5];
    let len = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    let mut payload = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut payload)?;
    }
    Ok((stream_id, kind, flags, payload))
}

fn hex32(hex: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    out
}

fn bridge_stress() -> io::Result<()> {
    let ep = std::env::var("CLIM_REMOTE_BRIDGE").unwrap();
    let tok = hex32(&std::env::var("CLIM_BRIDGE_TOKEN").unwrap());
    #[cfg(windows)]
    let (mut from_host, mut to_host) = (b_connect(&ep)?, b_connect(&ep)?);
    #[cfg(unix)]
    let (mut from_host, mut to_host) = (
        std::os::unix::net::UnixStream::connect(&ep)?,
        std::os::unix::net::UnixStream::connect(&ep)?,
    );
    let _ = b_connect;
    let mut h1 = tok.to_vec();
    h1.push(1);
    b_write(&mut from_host, 0, 1, 0, &h1)?;
    let _ = b_read(&mut from_host)?;
    let mut h2 = tok.to_vec();
    h2.push(2);
    b_write(&mut to_host, 0, 1, 0, &h2)?;
    let _ = b_read(&mut to_host)?;

    let to_host = std::sync::Arc::new(std::sync::Mutex::new(to_host));
    let writer = to_host.clone();
    thread::spawn(move || {
        let mut big = vec![b'A'; 1024 * 1024];
        while let Ok((stream_id, kind, _flags, payload)) = b_read(&mut from_host) {
            if stream_id == 0 && kind == 2 {
                // Control echo: {"id":N,...}
                let text = String::from_utf8_lossy(&payload);
                let id_pos = text.find("\"id\":").unwrap() + 5;
                let id_end = text[id_pos..]
                    .find(|c: char| !c.is_ascii_digit())
                    .map_or(text.len(), |i| id_pos + i);
                let id = &text[id_pos..id_end];
                let resp = format!(r#"{{"id":{id},"result":"ok"}}"#);
                let mut w = writer.lock().unwrap();
                if b_write(&mut *w, 0, 3, 0, resp.as_bytes()).is_err() {
                    break;
                }
            } else if stream_id > 0 && kind == 2 {
                let text = String::from_utf8_lossy(&payload);
                if text.contains("\"terminal.open\"") {
                    let resp = br#"{"id":0,"result":{"sessionId":"s-1","startSeq":0,"truncated":false,"writable":true,"connState":"connected","tool":"bash"}}"#;
                    let mut w = writer.lock().unwrap();
                    if b_write(&mut *w, stream_id, 3, 0, resp).is_err() {
                        break;
                    }
                    let mut out = vec![b'O'];
                    out.extend_from_slice(&2u64.to_be_bytes());
                    out.extend_from_slice(b"ok");
                    let _ = b_write(&mut *w, stream_id, 5, 0, &out);
                } else {
                    let resp = br#"{"id":0,"result":{"accepted":true}}"#;
                    {
                        let mut w = writer.lock().unwrap();
                        if b_write(&mut *w, stream_id, 3, 0, resp).is_err() {
                            break;
                        }
                    }
                    // Stream 10 x 1 MiB frames back to the host.
                    let tx = writer.clone();
                    thread::spawn(move || {
                        let mut chunk = vec![b'A'; 1024 * 1024];
                        for i in 0..10u8 {
                            chunk[0] = i;
                            let flags = if i == 9 { 0x01 } else { 0 };
                            let mut w = tx.lock().unwrap();
                            if b_write(&mut *w, stream_id, 5, flags, &chunk).is_err() {
                                break;
                            }
                        }
                    });
                }
            } else if stream_id > 0 && kind == 5 && !payload.is_empty() && payload[0] == b'D' {
                let mut w = writer.lock().unwrap();
                let _ = b_write(&mut *w, stream_id, 7, 0, &[]);
            } else if stream_id > 0 && kind == 7 {
                let mut w = writer.lock().unwrap();
                let _ = b_write(&mut *w, stream_id, 7, 0, &[]);
            }
            big[0] = 0;
        }
    });

    // Main thread keeps JSON-RPC stdin/stdout loop completely unblocked.
    let mut seq = 0u64;
    loop {
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        seq += 1;
        if line.contains("\"initialize\"") {
            response(
                seq,
                r#"{"apiVersion":1,"id":"example.bridge","version":"1.0.0"}"#,
            )?;
        } else if line.contains("\"ping\"") {
            response(seq, r#""pong""#)?;
        } else if line.contains("\"shutdown\"") {
            response(seq, "null")?;
            break;
        } else {
            response(seq, "null")?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("helper") {
        let _lock = fs::File::create("helper.lock")?;
        _lock.lock()?;
        fs::write("helper.ready", "ok")?;
        thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    for key in [
        "CLI_MANAGER_AGENT_CHANNEL",
        "CLI_MANAGER_HOME",
        "CARGO_MANIFEST_DIR",
        "GITHUB_TOKEN",
        "OPENAI_API_KEY",
    ] {
        assert!(std::env::var_os(key).is_none());
    }
    assert_eq!(
        fs::canonicalize(std::env::var_os("HOME").unwrap())?,
        fs::canonicalize(".")?
    );
    if std::env::args().nth(1).as_deref() == Some("--clim-terminal-v1") {
        return terminal();
    }
    fs::write("started", "ok")?;
    let mode = fs::read_to_string("mode").unwrap_or_else(|_| "hello".into());
    if mode == "hello" {
        assert!(std::env::var_os("CLIM_REMOTE_BRIDGE").is_none());
        assert!(std::env::var_os("CLIM_BRIDGE_TOKEN").is_none());
        return hello::main();
    }
    if mode == "bridge-stress" {
        return bridge_stress();
    }
    frame()?;
    let id = r#"{"apiVersion":1,"id":"example.hello","version":"1.0.0"}"#;
    match mode.as_str() {
        "bad-pong" | "hang-after-start" => {
            response(1, &id.replace("1.0.0", "1.2.3"))?;
            frame()?;
            if mode == "hang-after-start" {
                response(2, r#""pong""#)?;
                frame()?;
            } else {
                response(2, "null")?;
            }
            thread::sleep(Duration::from_secs(30));
        }
        "wrong-sequence" => return response(2, id),
        "too-large" => {
            println!("{}", "x".repeat(70000));
            return Ok(());
        }
        "malformed" => {
            println!("not json");
            return Ok(());
        }
        "wrong-api" => return response(1, &id.replace(":1,", ":2,")),
        "crash" => {
            response(1, id)?;
            frame()?;
            std::process::exit(12);
        }
        "timeout" => {
            response(1, id)?;
            thread::sleep(Duration::from_secs(30));
        }
        "tree" => {
            let mut helper = Command::new(std::env::current_exe()?);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                helper.creation_flags(0x0800_0000);
            }
            let mut child = helper.arg("helper").spawn()?;
            while !std::path::Path::new("helper.ready").exists() {
                thread::sleep(Duration::from_millis(5));
            }
            response(1, id)?;
            frame()?;
            response(2, "null")?;
            let _ = child.wait();
        }
        "disconnected" => {
            response(1, id)?;
            frame()?;
            response(2, r#""pong""#)?;
        }
        "graceful" => {
            response(1, id)?;
            frame()?;
            response(2, "null")?;
            fs::write("stopped", "ok")?;
        }
        _ => unreachable!(),
    }
    Ok(())
}
