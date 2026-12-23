//! Built as a separate process by runtime/tests.rs, never included in the application.
#[path = "../../../examples/plugins/hello/main.rs"]
mod hello;
use std::{
    fs,
    io::{self, Write},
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

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("helper") {
        let _lock = fs::File::create("helper.lock")?;
        _lock.lock()?;
        fs::write("helper.ready", "ok")?;
        thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    for key in [
        "FARDOCK_AGENT_CHANNEL",
        "FARDOCK_HOME",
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
    fs::write("started", "ok")?;
    let mode = fs::read_to_string("mode")?;
    if mode == "hello" {
        return hello::main();
    }
    frame()?;
    let id = r#"{"apiVersion":1,"id":"example.hello","version":"1.0.0"}"#;
    match mode.as_str() {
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
