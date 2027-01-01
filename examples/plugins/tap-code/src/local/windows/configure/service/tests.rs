use super::*;
use serde_json::json;

struct Fixture {
    version: String,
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
            let image = self.root.join("releases").join(&self.version).join(SERVER);
            let staged = self
                .root
                .join("releases/pre-0.0.4-fardock.build.9001")
                .join(SERVER);
            let cleanup = "Get-Process tap-code-server -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:QA_IMAGE -or $_.Path -eq $env:QA_STAGED_IMAGE } | ForEach-Object { $_.Kill(); $_.WaitForExit(3000) }";
            let _ = ps
                .env("QA_IMAGE", image)
                .env("QA_STAGED_IMAGE", staged)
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
    let archive =
        PathBuf::from(std::env::var_os("TAP_QA_ARCHIVE").context("Missing test archive")?);
    let tmp = tempfile::Builder::new().prefix("tap-service-").tempdir()?;
    let local = tmp.path().join("local");
    let roaming = tmp.path().join("roaming");
    fs::create_dir(&local)?;
    fs::create_dir(&roaming)?;
    let version = deployment::service_fixture(&local, &roaming, &archive)
        .context("isolated base archive install")?;
    let root = local.join("tap-code");
    let _guard = Fixture {
        version: version.clone(),
        cwd: std::env::current_dir()?,
        root: root.clone(),
    };
    let path = roaming.join("tap-code/server.env");
    let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    // An unavailable tunnel is only the old setting. Never actually bind it.
    let saved = SocketAddrV4::new(Ipv4Addr::new(100, 96, 10, 20), addr.port());
    fs::write(&path, format!("# preserved\r\nTAP_CODE_LISTEN={saved}\r\n"))?;
    let expected = addr.to_string().parse()?;
    let run = |action: &str, ticket: Ticket| -> Result<()> {
        let system = std::env::var_os("SystemRoot").context("No Windows")?;
        // The host's separately consented service entry, not the panel Job.
        let mut worker = Command::new(std::env::current_exe()?);
        worker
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
            // A restricted CI job may keep the whole fixture, including Core, inside
            // the test job. This mode tests switching, not independent job creation.
            .creation_flags(if std::env::var_os("TAP_QA_CONTAINED").is_some() {
                CREATE_NO_WINDOW
            } else {
                CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB
            })
            .stdin(Stdio::piped());
        if action == "fixture.activation.failure" {
            worker.env("TAP_QA_FAIL_STAGED_START", "1");
        }
        let mut proc = worker
            .spawn()
            .context("Isolated service test requires a Job allowing independent service launch")?;
        serde_json::to_writer(
            proc.stdin.take().unwrap(),
            &json!({"action":action,"request":ticket}),
        )?;
        ensure!(proc.wait()?.success(), "Failed independent service entry");
        Ok(())
    };
    run("component.listen", Ticket::start(saved, expected))?;
    assert_eq!(
        fs::read_to_string(&path)?,
        format!("# preserved\r\nTAP_CODE_LISTEN={addr}\r\n")
    );
    sleep(Duration::from_millis(550));
    let core = discover_at(&root).context("Core did not survive worker exit")?;
    ensure!(
        healthy(&core) && core.base == format!("http://{addr}"),
        "Wrong service"
    );
    std::env::set_current_dir(tmp.path())?;
    let c = if version == deployment::CURRENT {
        core.connect()?
    } else {
        ensure!(
            !core.can_authorize() && core.can_manage(),
            "Unexpected fork permissions"
        );
        // Issue a synthetic device only in this fixture's fresh database. The
        // ordinary plugin must not gain the ability to mint tokens on forks.
        let out = Command::new(root.join("releases").join(&version).join(SERVER))
            .env_clear()
            .env(
                "SystemRoot",
                std::env::var_os("SystemRoot").context("No Windows")?,
            )
            .env("USERPROFILE", tmp.path())
            .arg("--data-dir")
            .arg(root.join("data"))
            .args(["token", "create", "--days", "1", "--label", "QA", "--plain"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        ensure!(
            out.status.success(),
            "Unable to create isolated test device"
        );
        Client::login(
            core.base.clone(),
            String::from_utf8(out.stdout)?.trim().to_owned(),
        )?
    };
    let core = if std::env::var_os("TAP_QA_SWITCH").is_some() {
        let plan =
            deployment::stage_fixture(&local, &archive, &version).context("isolated staging")?;
        let back = plan.reverse(&root)?;
        ensure!(healthy(&core), "stage affected service");
        let mut failure = Ticket::online(core, None)?;
        failure.switch = Some(plan.clone());
        run("fixture.activation.failure", failure)?;
        let core = discover_at(&root).context("Failed activation did not recover")?;
        ensure!(
            healthy(&core)
                && core.instance.image
                    == root
                        .join("releases")
                        .join(&version)
                        .join(SERVER)
                        .canonicalize()?,
            "Failed activation did not restore old version"
        );
        eprintln!("Isolated Core: failed activation restored original version and health");
        let mut upgrade = Ticket::online(core, None)?;
        upgrade.switch = Some(plan.clone());
        run("component.restart", upgrade)?;
        let upgraded = discover_at(&root).context("Switch failed")?;
        ensure!(
            healthy(&upgraded)
                && upgraded.instance.image
                    == root
                        .join("releases")
                        .join(&plan.to)
                        .join(SERVER)
                        .canonicalize()?,
            "Incorrect switch target"
        );
        let mut revert = Ticket::online(upgraded, None)?;
        revert.switch = Some(back);
        run("component.restart", revert)?;
        let restored = discover_at(&root).context("Revert failed")?;
        ensure!(
            healthy(&restored)
                && restored.instance.image
                    == root
                        .join("releases")
                        .join(&version)
                        .join(SERVER)
                        .canonicalize()?,
            "Incorrect rollback"
        );
        eprintln!(
            "Isolated Core: stage while online, digest rejection, switch and rollback verified"
        );
        restored
    } else {
        core
    };
    let project = tmp.path().join("sample");
    fs::create_dir(&project)?;
    let p = c.post("/projects", json!({"name":"QA","path":project}))?;
    let launch = c.post(
        "/sessions",
        json!({"projectId":p["id"],"agent":"shell","cols":96,"rows":28}),
    )?;
    let id = crate::core::key(&launch["id"])?;
    let before = core.instance.pid;
    let initial = c.get("/sessions")?;
    let guarded = initial[0]["restartEnds"] == true;
    if guarded {
        let log = fs::read(root.join("data/logs/tap-code.log")).unwrap_or_default();
        let job_blocked = String::from_utf8_lossy(&log).contains("Job 不允许子程序脱离");
        eprintln!("Isolated Core: restartEnds=true, restricted Windows Job reported={job_blocked}");
        ensure!(
            std::env::var_os("TAP_QA_VERIFY_GUARD").is_some(),
            "Expected a held session, got restartEnds=true"
        );
        ensure!(
            initial[0]["id"] == id && check_impact(&initial).is_err(),
            "Missing restart guard"
        );
        let denied = Ticket::online(core.clone(), None)?
            .execute("component.restart", root.clone(), path.clone())
            .expect_err("cannot restart non-held sessions");
        ensure!(
            denied.to_string().contains("protect active sessions") && healthy(&core),
            "Unexpected denial: {denied}"
        );
        c.terminate(id)?;
        let until = std::time::Instant::now() + Duration::from_secs(8);
        while check_impact(&c.get("/sessions")?).is_err() {
            ensure!(std::time::Instant::now() < until, "Test shell did not exit");
            sleep(Duration::from_millis(100));
        }
    } else {
        ensure!(check_impact(&initial)? == 1, "Missing held session");
    }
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
        rows[0]["id"] == id && check_impact(&rows)? == usize::from(!guarded),
        "Unexpected session state after restart"
    );
    run("fixture.rollback", Ticket::online(new, None)?)?;
    let restored = discover_at(&root).context("Missing restored Core")?;
    if !guarded {
        c.terminate(id)?;
    }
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
    let root = dir.join("local").join("tap-code");
    let mut data = Vec::new();
    std::io::stdin().take(1025).read_to_end(&mut data)?;
    let frame: crate::sdk::component::Request<Ticket> = serde_json::from_slice(&data)?;
    let current = configured(&fs::read_to_string(&path)?)?;
    ensure!(
        frame.request.expected.ip() == &Ipv4Addr::LOCALHOST
            && (current.ip() == &Ipv4Addr::LOCALHOST
                || (frame.action == "component.listen"
                    && frame.request.previous.is_none()
                    && frame.request.change_from == Some(current)
                    && *current.ip() == Ipv4Addr::new(100, 96, 10, 20))),
        "Non-local test destination"
    );
    if frame.action == "fixture.activation.failure" {
        let err = frame
            .request
            .execute("component.restart", root, path)
            .expect_err("should fail before boot");
        ensure!(
            err.to_string().contains("Previous Core restored"),
            "Expected rollback: {err}"
        );
        return Ok(());
    }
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
            && c.get("/sessions")?[0]["id"] == id
            && check_impact(&c.get("/sessions")?)? == check_impact(&rows)?,
        "Session lost after rollback"
    );
    Ok(())
}

#[test]
fn cold_change_pins_saved_address_and_port_and_rolls_back_without_retry() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().to_owned();
    let env_path = root.join("server.env");
    let old = "# local\r\nTAP_CODE_LISTEN=100.96.10.20:3012\r\nX=keep\r\n";
    let saved = saved_listener(old)?;
    let expected = "127.0.0.1:3012".parse()?;
    let ticket = Ticket::start(saved, expected);
    assert!(
        ticket
            .start_backup(Some(old.replace("10.20", "10.21")))
            .is_err()
    );
    assert!(
        Ticket::start(saved, "127.0.0.1:3013".parse()?)
            .start_backup(Some(old.into()))
            .is_err()
    );
    assert!(
        Ticket::start(saved, saved)
            .start_backup(Some(old.into()))?
            .is_none()
    );
    let backup = ticket.start_backup(Some(old.into()))?.unwrap();
    assert_eq!(backup.next, old.replace("100.96.10.20", "127.0.0.1"));
    fs::write(&env_path, &backup.next)?;
    let mut op = Operation {
        root,
        env_path: env_path.clone(),
        before: None,
        expected,
        backup: Some(backup),
        live: vec![],
        stop: false,
        recovering: false,
        applied: true,
    };
    assert!(op.complete(None, Some("failed".into())).is_err());
    assert!(!op.recovering);
    assert_eq!(fs::read_to_string(env_path)?, old);
    let busy = std::net::TcpListener::bind("127.0.0.1:0")?;
    assert!(check_start_port(busy.local_addr()?.to_string().parse()?).is_err());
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
