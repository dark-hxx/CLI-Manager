use super::*;
use std::{fs, time::Duration};

#[test]
fn reject_oversized_partial_duplicate_and_non_rpc_frames() {
    for bad in [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":true}".to_owned(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"id\":2,\"result\":null}\n".to_owned(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{},\"result\":null}\n".to_owned(),
        format!(
            "{}{}\n",
            " ".repeat(MAX_FRAME),
            r#"{"jsonrpc":"2.0","id":1,"result":null}"#
        ),
    ] {
        assert!(read_response(&mut bad.as_bytes()).is_none());
    }
    let mut lines = &b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":true}\r\n{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":null}\n"[..];
    assert_eq!(read_response(&mut lines).unwrap().id, 1);
    assert_eq!(read_response(&mut lines).unwrap().id, 2);
    assert!(read_response(&mut lines).is_none());
}

#[test]
fn real_sidecar_handshake_ping_shutdown_errors_timeout_and_tree_reaping() -> Result<()> {
    let root = tempfile::tempdir()?;
    let executable = root
        .path()
        .join(format!("插件 demo{}", std::env::consts::EXE_SUFFIX));
    let mut build = Command::new("rustc");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        build.creation_flags(0x0800_0000);
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins/runtime/fixture.rs");
    let status = build
        .arg("--edition=2024")
        .arg(fixture)
        .arg("-o")
        .arg(&executable)
        .status()?;
    ensure!(status.success(), "fixture compile failed");

    let run = |mode: &str, id: &str, version: &str| -> Result<Process> {
        let storage = root.path().join(mode);
        fs::create_dir_all(&storage)?;
        fs::write(storage.join("mode"), mode)?;
        Process::start(&executable, &storage, id, version)
    };
    let launch = |mode: &str| run(mode, "example.hello", "1.0.0");
    let mut hello = run("hello", "example.hello", "1.2.3-preview+local")?;
    assert!(root.path().join("hello/started").is_file());
    assert_ne!(hello.pid(), std::process::id());
    hello.ping()?;
    hello.ping()?;
    hello.stop()?;
    assert!(hello.exited());
    hello.stop()?;
    assert!(run("hello", "different.id", "1.0.0").is_err());

    for bad in ["wrong-sequence", "malformed", "too-large", "wrong-api"] {
        assert!(launch(bad).is_err(), "{bad}");
    }
    let mut graceful = launch("graceful")?;
    graceful.stop()?;
    assert!(root.path().join("graceful/stopped").is_file());

    let mut crash = launch("crash")?;
    assert!(crash.ping().is_err() && crash.exited());

    let mut gone = launch("disconnected")?;
    gone.ping()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while !gone.exited() {
        assert!(Instant::now() < deadline, "missed exit");
        thread::sleep(Duration::from_millis(10));
    }
    let mut stalled = launch("timeout")?;
    let started = Instant::now();
    assert!(stalled.ping().is_err() && stalled.exited());
    assert!(started.elapsed() < Duration::from_secs(8));

    let mut tree = launch("tree")?;
    let lock = fs::File::open(root.path().join("tree/helper.lock"))?;
    assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
    tree.stop()?;
    let until = Instant::now() + Duration::from_secs(3);
    while lock.try_lock().is_err() {
        assert!(Instant::now() < until, "plugin helper survived stop");
        thread::sleep(Duration::from_millis(10));
    }
    lock.unlock()?;
    fs::remove_file(root.path().join("tree/helper.ready"))?;
    drop(launch("tree")?);
    let until = Instant::now() + Duration::from_secs(3);
    while lock.try_lock().is_err() {
        assert!(Instant::now() < until, "plugin helper survived drop");
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
