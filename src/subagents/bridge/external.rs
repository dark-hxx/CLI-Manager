//! Optional, writer-scoped relay. External events never acquire a PTY, a transcript
//! directory or the identity of a managed tab.
use super::*;
use std::collections::HashMap;
const RELAY: &str = ".external-hook";
const EXTERNAL: &str = "cli-manager-external-";

fn supported(tool: Tool) -> bool {
    matches!(tool, Tool::Claude | Tool::Codex | Tool::Kimi | Tool::Grok)
}
pub(super) fn destination(root: &Path, source: &str) -> Option<PathBuf> {
    if !Tool::CLIS
        .iter()
        .any(|t| supported(*t) && t.command() == source)
    {
        return None;
    }
    let marker = root.join(RELAY);
    let key = read_marker(&marker)?;
    scoped_inbox(&key, EXTERNAL)
}

fn read_marker(path: &Path) -> Option<String> {
    crate::local_fs::local_drive_metadata(path).filter(|m| m.is_file() && m.len() <= 64)?;
    let mut key = String::new();
    open_regular(path)
        .ok()?
        .take(65)
        .read_to_string(&mut key)
        .ok()?;
    Some(key)
}

struct Listener {
    dir: tempfile::TempDir,
    marker: PathBuf,
}
impl Listener {
    fn bind(root: &Path) -> std::io::Result<Self> {
        let dir = channel(EXTERNAL)?;
        let marker = root.join(RELAY);
        let mut staged = tempfile::NamedTempFile::new_in(root)?;
        staged.write_all(
            dir.path()
                .file_name()
                .unwrap_or_default()
                .as_encoded_bytes(),
        )?;
        staged.persist(&marker)?;
        Ok(Self { dir, marker })
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if read_marker(&self.marker).as_deref()
            == self.dir.path().file_name().and_then(|n| n.to_str())
        {
            let _ = fs::remove_file(&self.marker);
        }
    }
}

#[derive(Default)]
struct Sessions {
    tasks: HashMap<(&'static str, String), Task>,
}
impl Sessions {
    fn accept(&mut self, e: &Signal) -> Option<(Tool, crate::settings::Event)> {
        let tool = e.source.filter(|&t| supported(t))?;
        if !e.valid() || matches!(e.kind, Kind::SubagentStart | Kind::SubagentStop) {
            return None;
        }
        let key = (tool.command(), e.parent.clone());
        if self.tasks.len() >= 128 && !self.tasks.contains_key(&key) {
            let oldest = self
                .tasks
                .iter()
                .min_by_key(|(_, task)| task.sent)
                .map(|(k, _)| k.clone())?;
            self.tasks.remove(&oldest);
        }
        Some((tool, self.tasks.entry(key).or_default().transition(e)?))
    }
}

impl Workspace {
    pub(crate) fn sync_external_hooks(&mut self, cx: &mut Context<Self>) {
        self.preferences.external_listener = None;
        if !self.workspace_writable() || !self.prefs.appearance.notifications.external {
            return;
        }
        let Ok(root) = crate::model::data_dir() else {
            return;
        };
        self.preferences.external_listener = Some(cx.spawn(async move |view, cx| {
            let listener = cx
                .background_executor()
                .spawn(async move { Listener::bind(&root) })
                .await;
            let Ok(listener) = listener else {
                let _ = view.update(cx, |ui, cx| {
                    ui.prefs.appearance.notifications.external = false;
                    ui.save();
                    ui.show(
                        ui.t(
                            "无法建立外部 Hook 通道，已关闭接收",
                            "External relay unavailable. Reception disabled.",
                        ),
                        cx,
                    );
                });
                return;
            };
            let mut sessions = Sessions::default();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let path = listener.dir.path().to_owned();
                let events = cx
                    .background_executor()
                    .spawn(async move { Bridge::drain(&path) })
                    .await;
                if events.is_empty() {
                    continue;
                }
                if view
                    .update(cx, |ui, cx| {
                        for e in events {
                            if let Some((tool, event)) = sessions.accept(&e) {
                                ui.receive_notice(tool, event, None, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

#[test]
fn external_relay_expires_and_is_not_a_managed_channel() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path();
    assert!(destination(path, "claude").is_none());
    let relay = Listener::bind(path)?;
    for tool in ["pi", "agy", "opencode", "other"] {
        assert!(destination(path, tool).is_none());
    }
    assert_eq!(
        destination(path, "codex").as_deref(),
        Some(relay.dir.path())
    );
    let managed = Bridge::new()?;
    fs::write(path.join(RELAY), managed.key().unwrap())?;
    assert!(destination(path, "codex").is_none());
    let later = Listener::bind(path)?;
    drop(relay);
    assert_eq!(destination(path, "kimi").as_deref(), Some(later.dir.path()));
    drop(later);
    assert!(destination(path, "kimi").is_none());
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires CLI_MANAGER_TEST_BINARY from the native build"]
fn mac_hook_binary_roundtrip() -> anyhow::Result<()> {
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        process::{Command, Stdio},
    };
    let binary = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_BINARY").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let executable = root.join("测试 app's $USER \u{60}quoted\u{60}");
    symlink(binary, &executable)?;
    let settings = super::super::hooks::analyze(
        Tool::Claude,
        &executable,
        &root.join("settings.json"),
        b"{}",
        &toml::Table::new(),
        None,
        false,
    )
    .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&settings.after)?;
    let run = |event: &str, key: Option<&str>| -> anyhow::Result<()> {
        let command = doc["hooks"][event][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .current_dir(root)
            .env("CLI_MANAGER_HOME", root)
            .env("HOME", root)
            .env("TMPDIR", root);
        if let Some(key) = key {
            cmd.env(KEY, key);
        }
        let mut child = cmd.args(["-c", command]).stdin(Stdio::piped()).spawn()?;
        let mut input = serde_json::json!({
            "session_id":"018f0012-aaaa-4000-8181-0123456789ab",
            "hook_event_name":event,
            "prompt":"private",
            "transcript_path":"/ignore/this"
        });
        if event == "SubagentStart" {
            input["agent_id"] = "child-123".into();
        }
        // For a disabled or expired channel the callback can exit without reading.
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes());
        assert!(child.wait()?.success());
        Ok(())
    };
    let listener = Listener::bind(root)?;
    let bridge = Bridge::new()?;
    let key = bridge.key().unwrap();
    let dir = bridge.dir.path();
    assert_eq!(dir.metadata()?.permissions().mode() & 0o777, 0o700);
    run("SessionStart", Some(&key))?;
    run("SubagentStart", Some(&key))?;
    for file in fs::read_dir(dir)? {
        let data = fs::read_to_string(file?.path())?;
        assert!(!data.contains("private") && !data.contains("/ignore"));
    }
    let events = Bridge::drain(dir);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].source, Some(Tool::Claude));
    assert_eq!(events[1].agent.as_deref(), Some("child-123"));
    drop(bridge);
    run("Stop", Some(&key))?;
    run("Stop", Some("disabled"))?;
    assert!(Bridge::drain(listener.dir.path()).is_empty());
    run("Stop", None)?;
    let events = Bridge::drain(listener.dir.path());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, Kind::Stop);
    Ok(())
}

// Both platforms use the actual headless process. On the Mac runner this
// shares the existing mac_hook_binary_roundtrip test filter.
#[test]
#[ignore = "requires CLI_MANAGER_TEST_BINARY from the native build"]
fn mac_hook_binary_roundtrip_codex_protocols() -> anyhow::Result<()> {
    use std::process::{Command, Stdio};
    use std::time::Instant;
    let binary = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_BINARY").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    let root = tempfile::tempdir()?;
    let channel = Bridge::new()?;
    let run = |args: &[&str], event: &str, tool: &str| -> anyhow::Result<Vec<Signal>> {
        let mut command = Command::new(&binary);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .current_dir(root.path())
            .env("CLI_MANAGER_HOME", root.path())
            .env("CODEX_HOME", root.path())
            .env(KEY, channel.key().unwrap())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let data = serde_json::json!({
            "session_id":"018f0012-aaaa-4000-8181-0123456789ab",
            "hook_event_name":event,"tool_name":tool,"prompt":"not forwarded"
        });
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(data.to_string().as_bytes());
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("Hook did not exit within the configured timeout");
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let output = child.wait_with_output()?;
        assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
        Ok(Bridge::drain(channel.dir.path()))
    };
    for (callback, event, tool, expected) in [
        ("SessionStart", "SessionStart", "", Kind::SessionStart),
        (
            "Notification",
            "PreToolUse",
            "request_user_input_async",
            Kind::Question,
        ),
        ("ToolStart", "PreToolUse", "Read", Kind::PreToolUse),
        ("ToolStop", "PostToolUse", "Read", Kind::PostToolUse),
        ("Stop", "Stop", "", Kind::Stop),
    ] {
        for args in [
            &["__hook", "--source", "codex", "--event", callback][..],
            &["--subagent-hook", "codex"][..],
        ] {
            let events = run(args, event, tool)?;
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].source, Some(Tool::Codex));
            assert_eq!(events[0].kind, expected);
            assert!(!serde_json::to_string(&events[0])?.contains("not forwarded"));
            let raw = fs::read_to_string(root.path().join(".codex-hook-status.json"))?;
            let snapshot: serde_json::Value = serde_json::from_str(&raw)?;
            assert_eq!(snapshot.as_object().unwrap().len(), 1);
            let snapshot = &snapshot["latest"];
            assert_eq!(snapshot.as_object().unwrap().len(), 3);
            assert_eq!(snapshot["event"], serde_json::to_value(expected)?);
            assert_eq!(snapshot["outcome"], "Queued");
            assert!(snapshot["at_ms"].is_i64() && raw.len() <= 256);
        }
    }
    assert!(
        run(
            &["__hook", "--source", "codex", "--event", "Stop"],
            "SessionStart",
            ""
        )?
        .is_empty()
    );
    let outcome = || -> anyhow::Result<String> {
        let raw = fs::read(root.path().join(".codex-hook-status.json"))?;
        Ok(
            serde_json::from_slice::<serde_json::Value>(&raw)?["latest"]["outcome"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    };
    assert_eq!(outcome()?, "Invalid");
    assert!(run(&["__hook"], "Stop", "")?.is_empty());
    for i in 0..128 {
        fs::write(channel.dir.path().join(i.to_string()), b"")?;
    }
    assert!(run(&["--subagent-hook", "codex"], "Stop", "")?.is_empty());
    assert_eq!(outcome()?, "Busy");
    Ok(())
}
