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
        return out.write_all(b"X\0\0\0\x04\0\0\0\x07").and_then(|_| out.flush());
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
        return hello::main();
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
