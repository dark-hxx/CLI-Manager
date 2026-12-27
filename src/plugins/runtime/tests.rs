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
    let storage = root.path().join("hello");
    let spec = super::super::services::PanelSpec {
        title: "QA".into(),
        body: String::new(),
        qr: None,
        live: None,
        actions: vec![super::super::services::PanelAction {
            id: "input".into(),
            label: "Paste".into(),
            confirm: true,
            paste: true,
        }],
    };
    hello.show_panel(Some(1), &spec);
    assert!(hello.check_action(Some(2), "input", Some("a")).is_err());
    hello.show_panel(Some(1), &spec);
    assert!(hello.check_action(Some(1), "input", None).is_err());
    hello.show_panel(Some(1), &spec);
    hello.check_action(Some(1), "input", Some("a"))?;
    assert!(hello.check_action(Some(1), "input", Some("a")).is_err());
    let live = serde_json::from_value(serde_json::json!({
        "title":"Test","body":"","actions":[], "live":{"poll":"tick","controls":[
            {"type":"choice","id":"pick","label":"Pick","selected":"x","options":[{"value":"x","label":"X"}]}
        ]}
    }))?;
    for (action, text) in [
        ("tick", Some("unexpected")),
        ("pick", Some("other")),
        ("pick", None),
    ] {
        hello.show_panel(Some(1), &live);
        assert!(hello.check_action(Some(1), action, text).is_err());
    }
    hello.show_panel(Some(1), &live);
    assert!(hello.check_action(Some(1), "tick", None)?);
    assert!(hello.check_action(Some(1), "tick", None).is_err());
    hello.show_panel(Some(1), &live);
    assert!(!hello.check_action(Some(1), "pick", Some("x"))?);
    let wait = |ready: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !ready() {
            assert!(Instant::now() < deadline, "plugin terminal timeout");
            thread::sleep(Duration::from_millis(10));
        }
    };
    use crate::terminal::{Session, Size};
    let (mut control, _) = Session::attach_plugin(
        hello.open_terminal(&executable, &storage, "control", 100, 32, None)?,
        100,
    )?;
    wait(&|| !control.writable());
    assert!(!control.done() && !control.input(vec![b'n']));
    control.release_key(vec![b'n']);
    control.resize(Size {
        cols: 80,
        rows: 24,
        ..Size::INITIAL
    });
    wait(&|| control.writable());
    assert!(control.input(vec![b'y']));
    wait(&|| control.done());
    assert_eq!(control.code(), Some(7));
    let (failed, _) = Session::attach_plugin(
        hello.open_terminal(&executable, &storage, "interrupted", 100, 32, None)?,
        100,
    )?;
    wait(&|| failed.done());
    assert!(failed.code().is_none() && !failed.writable());
    hello.ping()?;
    assert!(
        hello
            .open_terminal(&executable, &storage, "malformed", 100, 32, None)
            .is_err()
    );
    let detached = hello.open_terminal(&executable, &storage, "detach", 100, 32, None)?;
    drop(detached);
    let until = Instant::now() + Duration::from_secs(3);
    while !storage.join("detached").exists() {
        assert!(
            Instant::now() < until,
            "missing explicit detach on discarded stream"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let (writer, unread) = hello
        .open_terminal(&executable, &storage, "blocked", 100, 32, None)?
        .split();
    let lock = fs::File::open(storage.join("blocked.lock"))?;
    assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
    assert!(writer.input(vec![1; 1024 * 1024]));
    // RPC and revocation must still work with both terminal pipes full and a live reader.
    hello.ping()?;
    hello.stop()?;
    assert!(!writer.writable() && !writer.input(vec![2]));
    let until = Instant::now() + Duration::from_secs(3);
    while lock.try_lock().is_err() {
        assert!(
            Instant::now() < until,
            "blocked terminal child survived stop"
        );
        thread::sleep(Duration::from_millis(10));
    }
    lock.unlock()?;
    drop(unread);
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
    let (linked, _) = Session::attach_plugin(
        crash.open_terminal(
            &executable,
            &root.path().join("crash"),
            "detach",
            100,
            32,
            None,
        )?,
        100,
    )?;
    assert!(crash.ping().is_err() && crash.exited());
    wait(&|| linked.done());
    assert!(!linked.input(vec![b'x']));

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
