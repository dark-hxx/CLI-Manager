use super::*;
use serde_json::json;

struct Fixture {
    cwd: PathBuf,
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.cwd);
        let local = self.root.parent().unwrap();
        let roaming = local.parent().unwrap().join("roaming");
        // Even on a failed assertion, only reap processes launched from the temp copy.
        if let Ok(mut ps) = powershell(local, &roaming) {
            let image = self
                .root
                .join("releases")
                .join(deployment::CURRENT)
                .join(SERVER);
            let cleanup = "Get-Process tap-code-server -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:QA_IMAGE } | ForEach-Object { $_.Kill(); $_.WaitForExit(3000) }";
            let _ = ps
                .env("QA_IMAGE", image)
                .args(["-Command", cleanup])
                .status();
        }
        let _ = fs::remove_dir(self.root.join("current"));
    }
}

// Run separately: login uses cwd; the service deliberately outlives the worker.
#[test]
#[ignore = "requires TAP_QA_ARCHIVE; starts only a temporary loopback Core"]
fn isolated_service_cycle() -> Result<()> {
    let archive = File::open(std::env::var_os("TAP_QA_ARCHIVE").context("Missing test archive")?)?;
    let tmp = tempfile::Builder::new().prefix("tap-service-").tempdir()?;
    let local = tmp.path().join("local");
    let roaming = tmp.path().join("roaming");
    fs::create_dir(&local)?;
    fs::create_dir(&roaming)?;
    deployment::service_fixture(&local, &roaming, archive)?;
    let root = local.join("tap-code");
    let _guard = Fixture {
        cwd: std::env::current_dir()?,
        root: root.clone(),
    };
    let path = roaming.join("tap-code/server.env");
    let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    fs::write(&path, format!("TAP_CODE_LISTEN={addr}\r\n"))?;
    let expected = addr.to_string().parse()?;
    let run = |action: &str, ticket: Ticket| -> Result<()> {
        let system = std::env::var_os("SystemRoot").context("No Windows")?;
        // The host's separately consented service entry, not the panel Job.
        let mut proc = Command::new(std::env::current_exe()?)
            .args([
                "service_launch_child",
                "--ignored",
                "--test-threads=1",
                "--nocapture",
            ])
            .env_clear()
            .env("SystemRoot", &system)
            .env("WINDIR", &system)
            .env("PATH", Path::new(&system).join("System32"))
            .envs(["USERPROFILE", "TMP", "TEMP"].map(|k| (k, tmp.path())))
            .current_dir(tmp.path())
            .creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
            .stdin(Stdio::piped())
            .spawn()?;
        serde_json::to_writer(
            proc.stdin.take().unwrap(),
            &json!({"action":action,"request":ticket}),
        )?;
        ensure!(proc.wait()?.success(), "Failed independent service entry");
        Ok(())
    };
    run("component.start", Ticket::start(expected))?;
    sleep(Duration::from_millis(550));
    let core = discover_at(&root).context("Core did not survive worker exit")?;
    ensure!(
        healthy(&core) && core.base == format!("http://{addr}"),
        "Wrong service"
    );
    std::env::set_current_dir(tmp.path())?;
    let c = core.connect()?;
    let project = tmp.path().join("sample");
    fs::create_dir(&project)?;
    let p = c.post("/projects", json!({"name":"QA","path":project}))?;
    let launch = c.post(
        "/sessions",
        json!({"projectId":p["id"],"agent":"shell","cols":96,"rows":28}),
    )?;
    let id = crate::core::key(&launch["id"])?;
    let before = core.instance.pid;
    ensure!(
        check_impact(&c.get("/sessions")?)? == 1,
        "Missing held session"
    );
    let mut stale = Ticket::online(core.clone(), None)?;
    stale.previous = Some((before, 0));
    ensure!(
        stale
            .execute("component.restart", root.clone(), path.clone())
            .is_err()
            && healthy(&core),
        "Stale restart not rejected"
    );
    run("component.restart", Ticket::online(core, None)?)?;
    let new = discover_at(&root).context("Missing restarted Core")?;
    ensure!(before != new.instance.pid && healthy(&new), "Old PID");
    let rows = c.get("/sessions")?;
    ensure!(
        rows[0]["id"] == id && check_impact(&rows)? == 1,
        "Missing original session"
    );
    run("fixture.rollback", Ticket::online(new, None)?)?;
    let restored = discover_at(&root).context("Missing restored Core")?;
    c.terminate(id)?;
    Operation::prepare_at(root.clone(), path, restored, &c, None, true)?.execute(Some(&c))?;
    ensure!(discover_at(&root).is_none(), "Service not stopped");
    Ok(())
}

#[test]
#[ignore = "only spawned by isolated_service_cycle"]
fn service_launch_child() -> Result<()> {
    let dir = std::env::current_dir()?;
    ensure!(
        dir.file_name()
            .is_some_and(|v| v.to_string_lossy().starts_with("tap-service-")),
        "Wrong fixture"
    );
    let path = dir.join("roaming/tap-code/server.env");
    ensure!(
        configured(&fs::read_to_string(&path)?)?.ip().is_loopback(),
        "Non-local address"
    );
    let root = dir.join("local").join("tap-code");
    let mut data = Vec::new();
    std::io::stdin().take(1025).read_to_end(&mut data)?;
    let frame: crate::sdk::component::Request<Ticket> = serde_json::from_slice(&data)?;
    if frame.action != "fixture.rollback" {
        let approved = crate::sdk::component::read::<Ticket>(&data[..])?;
        return approved.request.execute(&approved.action, root, path);
    }
    let c = Client::load()?.context("Missing test client")?;
    let rows = c.get("/sessions")?;
    let id = crate::core::key(&rows[0]["id"])?;
    let expected = frame.request.expected;
    let new = discover_at(&root).context("Missing fixture")?;
    // Simulate failed target startup after a successful stop. The replacement
    // listener is also loopback; never expose the test server on a LAN.
    let original = fs::read_to_string(&path)?;
    let mut change =
        Operation::prepare_at(root.clone(), path.clone(), new.clone(), &c, None, false)?;
    let blocked = std::net::TcpListener::bind("127.0.0.1:0")?;
    let target = blocked.local_addr()?.to_string().parse()?;
    change.expected = target;
    change.backup = Some(Backup {
        next: updated(&original, expected, target)?,
        old: Some(original.clone()),
    });
    let err = change
        .execute(Some(&c))
        .expect_err("Occupied port cannot start");
    ensure!(
        err.to_string().contains("original service restored"),
        "{err:#}"
    );
    ensure!(fs::read_to_string(&path)? == original, "Incorrect rollback");
    let restored = discover_at(&root).context("Missing restored Core")?;
    ensure!(
        restored.instance.pid != new.instance.pid
            && healthy(&restored)
            && c.get("/sessions")?[0]["id"] == id,
        "Session lost after rollback"
    );
    Ok(())
}

#[test]
fn malformed_tickets_cannot_reach_installation() {
    for data in [
        json!({"action":"component.start","request":{"command":"test"}}),
        json!({"action":"component.start","request":{"expected":"127.0.0.1:3001","path":"test"}}),
        json!({"overflow":"a".repeat(1100)}),
    ] {
        assert!(crate::sdk::component::read::<Ticket>(data.to_string().as_bytes()).is_err());
    }
}
