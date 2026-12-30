use super::*;
use crate::subagents::hooks;
use std::{
    io::{self, BufRead, BufReader},
    net::TcpListener,
    process::{Command, Stdio},
    time::Instant,
};

const FIRST: &str = "018f0012-aaaa-4000-8181-0123456789ab";
const NEXT: &str = "018f0012-bbbb-4000-8181-0123456789ab";

fn callback(kind: Kind, parent: &str, sent: u64) -> Signal {
    let input = serde_json::json!({"hook_event_name":kind,"session_id":parent,"source":"clear"});
    let mut signal = Signal::primary(Some(Tool::Codex), input.to_string().as_bytes()).unwrap();
    signal.sent = sent;
    signal
}

#[test]
fn codex_switch_replaces_only_the_auto_link_and_ignores_inherited_callbacks() -> anyhow::Result<()>
{
    let mut bridge = Bridge::new()?;
    let root = bridge.dir.path();
    let source = Source {
        tool: Tool::Codex,
        root: root.into(),
        cwd: root.into(),
        parent: FIRST.into(),
        file: root.join(format!("rollout-{FIRST}.jsonl")),
    };
    let mut pane = crate::subagents::Pane::new(source, false);
    let start = callback(Kind::SessionStart, NEXT, 2);
    pane.signal(NEXT, false);
    let (notice, replace) = bridge.accept_managed(&start, Some(&pane));
    assert!(notice.is_none() && !replace && bridge.task.parent.is_none());

    // 从历史续聊，首个回调就带有新的主会话 ID。
    pane.pending.clear();
    assert!(bridge.accept_managed(&start, Some(&pane)).1);
    pane.source.parent = NEXT.into();
    let prompt = callback(Kind::UserPromptSubmit, NEXT, 3);
    assert!(!bridge.accept_managed(&prompt, Some(&pane)).1);
    let late = callback(Kind::SessionStart, FIRST, 1);
    assert!(!bridge.accept_managed(&late, Some(&pane)).1);

    pane.linked_manually = true;
    let resume = callback(Kind::SessionStart, FIRST, 4);
    assert!(!bridge.accept_managed(&resume, Some(&pane)).1);
    assert_eq!(bridge.task.parent.as_deref(), Some(FIRST));
    Ok(())
}

#[test]
fn codex_rebinds_on_clear_or_first_prompt_only_in_its_own_channel() {
    use crate::settings::Event;
    for kind in [Kind::SessionStart, Kind::UserPromptSubmit] {
        let mut task = Task::default();
        let mut other = Task::default();
        for tab in [&mut task, &mut other] {
            tab.transition(&callback(Kind::SessionStart, FIRST, 1));
            tab.transition(&callback(Kind::UserPromptSubmit, FIRST, 2));
        }
        for ignored in [
            callback(Kind::SessionStart, NEXT, 1),
            callback(Kind::UserPromptSubmit, NEXT, 2),
            callback(Kind::Stop, NEXT, 3),
            callback(Kind::PermissionRequest, NEXT, 4),
        ] {
            assert!(task.transition(&ignored).is_none());
            assert_eq!(task.parent.as_deref(), Some(FIRST));
        }
        task.children.insert("previous".into());
        let notice = task.transition(&callback(kind, NEXT, 5));
        assert!(matches!(
            (kind, notice),
            (Kind::SessionStart, Some(Event::SessionStart))
                | (Kind::UserPromptSubmit, Some(Event::Running))
        ));
        assert!(task.children.is_empty());
        assert_eq!(other.parent.as_deref(), Some(FIRST));
        assert!(task.transition(&callback(kind, NEXT, 6)).is_none());
        assert!(
            task.transition(&callback(Kind::SessionStart, FIRST, 4))
                .is_none()
        );
        assert!(task.transition(&callback(Kind::Stop, FIRST, 7)).is_none());
        assert_eq!(task.parent.as_deref(), Some(NEXT));
        assert!(matches!(
            task.transition(&callback(Kind::Stop, NEXT, 8)),
            Some(Event::Finished)
        ));
    }
}

#[test]
fn claude_rebinds_on_clear_but_not_for_nested_or_foreign_sessions() -> anyhow::Result<()> {
    let start = |id: &str, source: serde_json::Value, sent| {
        let input =
            serde_json::json!({"hook_event_name":"SessionStart","session_id":id,"source":source});
        let mut signal = Signal::primary(Some(Tool::Claude), input.to_string().as_bytes()).unwrap();
        signal.sent = sent;
        // 回调进程与界面进程之间只靠落盘的事件传递。
        serde_json::from_slice::<Signal>(&serde_json::to_vec(&signal).unwrap()).unwrap()
    };
    let mut bridge = Bridge::new()?;
    let root = bridge.dir.path().to_owned();
    let mut pane = crate::subagents::Pane::new(
        Source {
            tool: Tool::Claude,
            root: root.clone(),
            cwd: root.clone(),
            parent: FIRST.into(),
            file: root.join(format!("{FIRST}.jsonl")),
        },
        false,
    );
    bridge.accept_managed(&start(FIRST, "startup".into(), 1), None);

    // 终端内嵌套运行的 claude -p 继承同一通道，不能抢走统计。
    let mut prompt = start(NEXT, "startup".into(), 3);
    prompt.kind = Kind::UserPromptSubmit;
    for ignored in [
        start(NEXT, "startup".into(), 2),
        start(NEXT, serde_json::json!(7), 2),
        prompt,
    ] {
        let (notice, rebind) = bridge.accept_managed(&ignored, Some(&pane));
        assert!(notice.is_none() && !rebind);
        assert_eq!(bridge.task.parent.as_deref(), Some(FIRST));
    }

    let clear = start(NEXT, "clear".into(), 4);
    let (notice, rebind) = bridge.accept_managed(&clear, Some(&pane));
    assert!(notice.is_some() && rebind);
    assert_eq!(bridge.task.parent.as_deref(), Some(NEXT));
    pane.source.parent = NEXT.into();
    let late = start(FIRST, "clear".into(), 3);
    assert!(!bridge.accept_managed(&late, Some(&pane)).1);
    // /resume 切回旧会话。手动关联的历史保留原选择。
    let resume = start(FIRST, "resume".into(), 5);
    assert!(bridge.accept_managed(&resume, Some(&pane)).1);
    pane.linked_manually = true;
    pane.source.parent = FIRST.into();
    let clear = start(NEXT, "clear".into(), 6);
    assert!(!bridge.accept_managed(&clear, Some(&pane)).1);
    assert_eq!(bridge.task.parent.as_deref(), Some(NEXT));
    Ok(())
}

// A real Codex process, but a synthetic user, provider and response. No real
// CLI Home, credentials, prompt, remote model or peripheral tools are needed.
#[test]
#[ignore = "requires CLI_MANAGER_TEST_CODEX and CLI_MANAGER_TEST_BINARY"]
fn live_codex_hook_roundtrip() -> anyhow::Result<()> {
    let binary = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_BINARY").unwrap());
    let cli = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_CODEX").unwrap());
    assert!(binary.is_absolute() && cli.is_absolute());
    let temp = tempfile::tempdir()?;
    #[cfg(target_os = "macos")]
    let root = temp.path().canonicalize()?;
    #[cfg(not(target_os = "macos"))]
    let root = temp.path().to_owned();
    let home = root.join(".codex");
    let cwd = root.join("project");
    fs::create_dir(&home)?;
    fs::create_dir(&cwd)?;
    let bridge = Bridge::new()?;
    let file = home.join("hooks.json");
    let generated = hooks::analyze(
        Tool::Codex,
        &binary,
        &file,
        b"{}",
        &toml::Table::new(),
        None,
        false,
    )
    .unwrap();
    fs::write(&file, &generated.after)?;
    let doc: serde_json::Value = serde_json::from_slice(&generated.after)?;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    server.set_nonblocking(true)?;
    let mut config = format!(
        r#"
model = "gpt-5.4"
model_provider = "fixture"
check_for_update_on_startup = false
[features]
hooks = true
api_key_model_discovery = false
[model_providers.fixture]
name = "Loopback"
base_url = "http://{}/v1"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
[projects.{}]
trust_level = "trusted"
"#,
        server.local_addr()?,
        serde_json::to_string(&cwd)?
    );
    // Test-only decisions for commands generated above, never loaded from disk.
    for event in ["SessionStart", "UserPromptSubmit", "Stop"] {
        let (name, key) = hooks::state_key(&file, event, 0);
        let hash = hooks::trust_hash(&name, &doc["hooks"][event][0]);
        config.push_str(&format!(
            "[hooks.state.{}]\ntrusted_hash = '{hash}'\n",
            serde_json::to_string(&key)?
        ));
    }
    fs::write(home.join("config.toml"), config)?;
    let mut cmd = Command::new(cli);
    cmd.env_clear();
    for key in ["PATH", "SystemRoot", "ComSpec", "TEMP", "TMP", "PATHEXT"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    let mut child = cmd
        .current_dir(&cwd)
        .env("HOME", &root)
        .env("USERPROFILE", &root)
        .env("CLI_MANAGER_HOME", &root)
        .env("CODEX_HOME", &home)
        .env(KEY, bridge.key().unwrap())
        .env("NO_PROXY", "127.0.0.1")
        .args([
            "exec",
            "--ephemeral",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "Reply OK.",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(55);
    let mut served = false;
    while child.try_wait()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Codex fixture timed out");
        }
        if let Ok((mut stream, _)) = server.accept() {
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            let mut size = 0;
            reader.read_line(&mut line)?;
            let request = line.starts_with("POST /v1/responses ");
            loop {
                line.clear();
                if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    size = length.trim().parse::<u64>()?;
                }
            }
            io::copy(&mut reader.take(size), &mut io::sink())?;
            if request {
                served = true;
                let body = concat!(
                    "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_fixture\"}}\n\n",
                    "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"msg_fixture\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"OK\"}]}}\n\n",
                    "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",\"status\":\"completed\"}}\n\n"
                );
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )?;
            } else {
                write!(
                    stream,
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )?;
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let status = child.wait()?;
    let events = Bridge::drain(bridge.dir.path());
    let kinds: Vec<_> = events.iter().map(|s| s.kind).collect();
    assert!(
        served && status.success(),
        "loopback={served}, exit={}, events={kinds:?}",
        status
    );
    assert_eq!(
        kinds,
        [Kind::SessionStart, Kind::UserPromptSubmit, Kind::Stop]
    );
    let snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".codex-hook-status.json"))?)?;
    assert_eq!(snapshot["latest"]["event"], "Stop");
    assert_eq!(snapshot["latest"]["outcome"], "Queued");
    assert!(snapshot.get("previous_failure").is_none());
    assert!(
        events
            .iter()
            .all(|s| s.source == Some(Tool::Codex) && s.parent == events[0].parent)
    );
    Ok(())
}

// Exercise the signed staging product without changing it or putting a test
// bundle in Applications. Both paths require POSIX quoting and unicode.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a signed CLI_MANAGER_TEST_BINARY in a CLI-Manager.app bundle"]
fn signed_bundle_callbacks_after_move() -> anyhow::Result<()> {
    let staged = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_BINARY").unwrap());
    const BIN: &str = "Contents/MacOS/cli-manager";
    let app = staged.ancestors().nth(3).unwrap();
    assert!(app.ends_with("CLI-Manager.app") && staged == app.join(BIN));
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let old = root.join("旧 目录/CLI-Manager.app");
    let new = root.join("用户's Applications/CLI-Manager.app");
    fs::create_dir(old.parent().unwrap())?;
    fs::create_dir(new.parent().unwrap())?;
    assert!(
        Command::new("/usr/bin/ditto")
            .arg(app)
            .arg(&old)
            .status()?
            .success()
    );
    let bridge = Bridge::new()?;
    let run = |command: &str| -> anyhow::Result<()> {
        let mut child = Command::new("/bin/sh")
            .env_clear()
            .current_dir(&root)
            .env("CLI_MANAGER_HOME", &root)
            .env("HOME", &root)
            .env("TMPDIR", &root)
            .env(KEY, bridge.key().unwrap())
            .args(["-c", command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(
            br#"{"hook_event_name":"Stop","session_id":"018f0012-aaaa-4000-8181-0123456789ab"}"#,
        )?;
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("packaged callback timed out");
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let output = child.wait_with_output()?;
        assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
        let events = Bridge::drain(bridge.dir.path());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source, Some(Tool::Codex));
        assert_eq!(events[0].kind, Kind::Stop);
        Ok(())
    };
    let legacy = |app: &Path| {
        format!(
            "'{}' __hook --source codex --event Stop",
            app.join(BIN).display().to_string().replace('\'', "'\\''")
        )
    };
    let original = serde_json::json!({"hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":legacy(&old),"timeout":15}]}]}});
    let inspect = |app: &Path, bytes: &[u8]| {
        hooks::analyze(
            Tool::Codex,
            &app.join(BIN),
            &root.join("hooks.json"),
            bytes,
            &toml::Table::new(),
            Some(crate::settings::HookModule::Stop),
            false,
        )
    };
    let issued = inspect(&old, b"{}").unwrap();
    let invoke = |bytes: &[u8]| -> anyhow::Result<()> {
        let doc: serde_json::Value = serde_json::from_slice(bytes)?;
        run(doc["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap())
    };
    run(&legacy(&old))?;
    invoke(&issued.after)?;
    fs::rename(&old, &new)?;
    assert!(!old.exists());
    run(&legacy(&new))?;
    for bytes in [&serde_json::to_vec(&original)?[..], &issued.after[..]] {
        let migrated = inspect(&new, bytes).unwrap();
        assert!(migrated.renamed && !migrated.trusted);
        invoke(&migrated.after)?;
        let current = inspect(&new, &migrated.after).unwrap();
        assert!(!current.renamed && !current.trusted);
    }
    super::native_tests::check_registrations(&new.join(BIN))
}

#[cfg(windows)]
#[test]
#[ignore = "requires local Codex; isolated Home and synthetic UserPromptSubmit hook"]
fn codex_tab_channel_roundtrip() -> anyhow::Result<()> {
    use crate::{
        model::Language,
        terminal::{Runtime, Session},
    };
    let dir = tempfile::tempdir_in(std::env::current_dir()?.join("target"))?;
    let home = dir.path().join(".codex");
    let cwd = dir.path().join("project");
    fs::create_dir(&home)?;
    fs::create_dir(&cwd)?;
    let file = home.join("hooks.json");
    let script = home.join("test.ps1");
    fs::write(
        &script,
        "[IO.File]::AppendAllText((Join-Path $PSScriptRoot 'channels.txt'), $env:CLI_MANAGER_AGENT_CHANNEL + [Environment]::NewLine)",
    )?;
    let command = format!(
        "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\"",
        script.display()
    );
    let group = serde_json::json!({"hooks":[{"type":"command","command":command,"timeout":10}]});
    let (name, key) = hooks::state_key(&file, "UserPromptSubmit", 0);
    let hash = hooks::trust_hash(&name, &group);
    fs::write(
        file,
        serde_json::json!({"hooks":{"UserPromptSubmit":[group]}}).to_string(),
    )?;
    fs::write(
        home.join("config.toml"),
        format!(
            "check_for_update_on_startup=false\nmodel_provider='fixture'\nmodel='gpt-5.4'\n[model_providers.fixture]\nname='fixture'\nbase_url='http://127.0.0.1:9/v1'\nwire_api='responses'\nrequest_max_retries=0\n[features]\nhooks=true\n[projects.'{}']\ntrust_level='trusted'\n[hooks.state.'{key}']\ntrusted_hash='{hash}'\n",
            cwd.display()
        ),
    )?;
    let mut sessions = Vec::new();
    for channel in ["first", "second"] {
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            home: Some(dir.path().to_owned()),
            lang: Language::English,
            custom_shell: None,
            agent_key: Some(channel.into()),
            connections: Default::default(),
            history: 1000,
            status: None,
        };
        let (session, _) = Session::spawn_project(&cwd, Tool::Codex, None, "", "", runtime)?;
        let deadline = Instant::now() + Duration::from_secs(12);
        while !session.text().contains("default") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_millis(900));
        session.input(b"test".to_vec());
        std::thread::sleep(Duration::from_millis(200));
        session.input(vec![13]);
        while !fs::read_to_string(home.join("channels.txt"))
            .unwrap_or_default()
            .lines()
            .any(|l| l.trim() == channel)
        {
            assert!(
                !session.done() && Instant::now() < deadline,
                "{}",
                session.text()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        sessions.push(session);
    }
    Ok(())
}
