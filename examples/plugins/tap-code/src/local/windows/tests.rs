use super::*;
use std::fs;

#[test]
fn require_unique_loopback_owned_by_core() {
    let ip = u32::from_ne_bytes([127, 0, 0, 1]);
    let port = 14761u16.to_be() as u32;
    let mut table = [2, 2, ip, port, 0, 0, 39, 2, ip, port + 1, 0, 0, 42];
    assert_eq!(unique_loopback(39, &table), Some((14761, None)));
    assert_eq!(unique_loopback(29, &table), None);
    assert_eq!(unique_loopback(39, &table[..11]), None);
    table[12] = 39;
    assert_eq!(unique_loopback(39, &table), None);
    table[0] = 1;
    table[2] = 0;
    assert_eq!(unique_loopback(39, &table), None);
}

#[test]
fn twin_requires_one_matching_loopback_and_one_unambiguous_private_listener() {
    let port = 14761u16.to_be() as u32;
    let ip = Ipv4Addr::new(192, 168, 54, 8);
    let lo = u32::from_ne_bytes([127, 0, 0, 1]);
    let addr = u32::from_ne_bytes(ip.octets());
    let mut table = [2, 2, addr, port, 0, 0, 39, 2, lo, port, 0, 0, 39];
    assert_eq!(unique_loopback(39, &table), Some((14761, Some(ip))));
    table[12] = 22;
    assert_eq!(unique_loopback(39, &table), None);
    table[12] = 39;
    table[9] = port + 1;
    assert_eq!(unique_loopback(39, &table), None);
    table[9] = port;
    for host in [[0, 0, 0, 0], [127, 0, 0, 1], [198, 51, 100, 12]] {
        table[2] = u32::from_ne_bytes(host);
        assert_eq!(unique_loopback(39, &table), None);
    }
    table[2] = u32::from_ne_bytes([100, 80, 0, 1]);
    assert_eq!(
        unique_loopback(39, &table),
        Some((14761, Some(Ipv4Addr::new(100, 80, 0, 1))))
    );
    table[6] = 22;
    table[2] = lo;
    assert_eq!(unique_loopback(39, &table), None);
}

#[test]
fn unknown_image_is_manual_and_records_are_not_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir_all(root.join("releases/test")).unwrap();
    let image = root.join("releases/test").join(SERVER);
    fs::write(&image, b"test").unwrap();
    assert!(managed_image(root, &image).is_some());
    assert!(tested_image(&image).is_none());
    fs::write(root.join(SERVER), b"test").unwrap();
    assert!(managed_image(root, &root.join(SERVER)).is_none());
    fs::write(root.join(".tap-code-managed"), b"").unwrap();
    fs::create_dir(root.join("data")).unwrap();
    for record in [
        "42".into(),
        "a".repeat(8193),
        serde_json::json!({
            "pid": std::process::id(), "exe": image
        })
        .to_string(),
    ] {
        fs::write(root.join("data/server.pid"), record).unwrap();
        assert!(discover_at(root).is_none());
    }
}

struct Fixture {
    cwd: PathBuf,
    process: std::process::Child,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.cwd);
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

// Run only this test with --ignored --test-threads=1: Client saves relative to cwd.
#[test]
#[ignore = "requires TAP_CODE_TEST_EXE (known server binary only)"]
fn isolated_core_login() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("test tap-code");
    let data = root.join("data");
    fs::create_dir_all(root.join("current")).unwrap();
    fs::create_dir(&data).unwrap();
    fs::write(root.join(".tap-code-managed"), b"").unwrap();
    let exe = root.join("current").join(SERVER);
    fs::copy(std::env::var_os("TAP_CODE_TEST_EXE").unwrap(), &exe).unwrap();
    let verified = tested_image(&exe).expect("unknown Core build");
    let address = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let system = std::env::var_os("SystemRoot").unwrap();
    let fixture = Fixture {
        cwd: std::env::current_dir().unwrap(),
        process: Command::new(&exe)
            .env_clear()
            .env("SystemRoot", &system)
            .env("WINDIR", &system)
            .env("PATH", Path::new(&system).join("System32"))
            .envs(
                [
                    "USERPROFILE",
                    "APPDATA",
                    "HOME",
                    "TEMP",
                    "TMP",
                    "LOCALAPPDATA",
                ]
                .map(|key| (key, &root)),
            )
            .current_dir(&root)
            .arg("--data-dir")
            .arg(&data)
            .args(["serve", "--listen", &address.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    };
    drop(verified);
    fs::write(
        data.join("server.pid"),
        serde_json::json!({
            "pid": fixture.process.id(), "exe": exe
        })
        .to_string(),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let core = loop {
        if let Some(core) = discover_at(&root) {
            break core;
        }
        assert!(Instant::now() < until, "isolated discovery failed");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(core.base, format!("http://{address}"));
    assert!(core.can_authorize());
    std::env::set_current_dir(temp.path()).unwrap();
    assert!(Client::load().unwrap().is_none());
    let mut client = core.connect().unwrap();
    client.bindings.insert(
        9,
        crate::core::Binding {
            project: "fixture".into(),
            ..Default::default()
        },
    );
    client.mobile = Some("https://qa.invalid".into());
    client.save().unwrap();
    let renewed = Client::login(client.base.clone(), client.token.clone()).unwrap();
    assert_eq!(renewed.bindings[&9].project, "fixture");
    assert_eq!(renewed.mobile, client.mobile);
    assert_eq!(client.base, core.base);
    assert_eq!(client.info().unwrap()["listenAddress"], address.to_string());
    assert_eq!(Client::load().unwrap().unwrap().base, core.base);
    // Exercise a host-confirmed import without a current project. This writes
    // only a synthetic profile into the temporary Core, never user credentials.
    let mut app = crate::App {
        detected: Some(core.clone()),
        ..Default::default()
    };
    assert!(app.project.is_none());
    assert!(app.begin_import("codex", None).is_err());
    assert!(matches!(
        app.begin_import("codex", Some(core.clone())).unwrap(),
        crate::sdk::Reply::ImportProfile { .. }
    ));
    let before = fs::read("connection.dpapi").unwrap();
    let profile = renewed.post(
        "/agents/codex/profiles",
        serde_json::json!({"name":"FarDock · QA", "env":[{"name":"QA_TEST", "value":"fixture"}]}),
    ).unwrap();
    let result = serde_json::from_value(serde_json::json!({"profiles":[profile["id"]]})).unwrap();
    let message = app.finish_import(result).unwrap();
    assert!(message.0.body.contains("已导入 1 个"));
    assert!(
        before == fs::read("connection.dpapi").unwrap(),
        "import modified bindings"
    );
    fs::remove_file(data.join("server.pid")).unwrap();
    assert!(core.check_running().is_err());
}
