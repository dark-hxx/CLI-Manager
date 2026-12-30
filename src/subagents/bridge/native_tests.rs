//! Run only registrations generated from empty fixtures, never a user's CLI command.
use super::*;
use crate::{settings::native::test_registration, subagents::hooks};
use serde_json::{Value, json};
use std::{
    process::{Command, Stdio},
    time::Instant,
};

const SESSION: &str = "018f0012-aaaa-4000-8181-0123456789ab";

#[test]
#[ignore = "requires CLI_MANAGER_TEST_BINARY and Node 22.6+ for the generated Pi extension"]
fn mac_hook_binary_roundtrip_native_registrations() -> anyhow::Result<()> {
    let binary = PathBuf::from(std::env::var_os("CLI_MANAGER_TEST_BINARY").unwrap());
    check_registrations(&binary)
}

fn shell(line: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/s", "/c"]).raw_arg(format!("\"{line}\""));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", line]);
        cmd
    }
}

fn run(
    root: &Path,
    channel: &Bridge,
    mut cmd: Command,
    input: Option<&Value>,
) -> anyhow::Result<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(root)
        .env("CLI_MANAGER_HOME", root)
        .env("HOME", root)
        .env_remove("WSL_DISTRO_NAME")
        .env_remove("CLI_MANAGER_PI_PID")
        .env_remove("NODE_OPTIONS")
        .env(KEY, channel.key().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // None keeps the writer open while polling, simulating a stalled CLI.
    if let Some(input) = input {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())?;
    }
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("native callback did not terminate");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let output = child.wait_with_output()?;
    anyhow::ensure!(
        output.status.success() && output.stderr.is_empty(),
        "callback failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(super) fn check_registrations(binary: &Path) -> anyhow::Result<()> {
    assert!(binary.is_absolute() && binary.is_file());
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let bridge = Bridge::new()?;
    let registration = |tool| test_registration(tool, binary.to_str().unwrap());
    let claude = hooks::analyze(
        Tool::Claude,
        binary,
        &root.join("settings.json"),
        b"{}",
        &toml::Table::new(),
        None,
        false,
    )
    .unwrap();
    let claude: Value = serde_json::from_slice(&claude.after)?;
    let kimi: toml::Table = std::str::from_utf8(&registration(Tool::Kimi))?.parse()?;
    let turn = kimi["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["event"].as_str() == Some("TurnStarted"))
        .unwrap();
    let grok: Value = serde_json::from_slice(&registration(Tool::Grok))?;
    let agy: Value = serde_json::from_slice(&registration(Tool::Agy))?;
    for (tool, line, input, expected) in [
        (
            Tool::Claude,
            claude["hooks"]["Stop"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap(),
            json!({"session_id":SESSION,"hook_event_name":"Stop"}),
            Kind::Stop,
        ),
        (
            Tool::Kimi,
            turn["command"].as_str().unwrap(),
            json!({"session_id":SESSION,"hook_event_name":"TurnStarted"}),
            Kind::UserPromptSubmit,
        ),
        (
            Tool::Grok,
            grok["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap(),
            json!({"sessionId":SESSION,"hookEventName":"PreToolUse","toolName":"Bash"}),
            Kind::PermissionRequest,
        ),
        (
            Tool::Agy,
            agy["cli-manager-antigravity"]["Stop"][0]["command"]
                .as_str()
                .unwrap(),
            json!({"conversationId":SESSION,"fullyIdle":true,"terminationReason":"ERROR"}),
            Kind::StopFailure,
        ),
    ] {
        let reply = if tool == Tool::Agy {
            r#"{"decision":"stop"}"#
        } else {
            ""
        };
        for (mut payload, valid) in [(json!({}), false), (input, true)] {
            payload["prompt"] = "private-marker".into();
            assert_eq!(
                run(root, &bridge, shell(line), Some(&payload))?,
                reply,
                "{tool:?}"
            );
            let events = Bridge::drain(bridge.dir.path());
            assert_eq!(events.len(), usize::from(valid), "{tool:?}");
            if valid {
                assert_eq!(events[0].source, Some(tool));
                assert_eq!(events[0].kind, expected);
            }
        }
        let saved = snapshot(root, tool)?;
        assert_eq!(saved["latest"]["outcome"], "Queued");
        assert_eq!(saved["latest"]["event"], json!(expected));
        assert_eq!(saved["previous_failure"]["outcome"], "Invalid");
        if tool == Tool::Agy {
            assert_eq!(run(root, &bridge, shell(line), None)?, reply);
            assert!(Bridge::drain(bridge.dir.path()).is_empty());
            assert_eq!(snapshot(root, tool)?["latest"]["outcome"], "InputTimeout");
        }
    }
    // Run the actual TypeScript generated by the settings page with a synthetic Pi host.
    fs::write(root.join("extension.mts"), registration(Tool::Pi))?;
    fs::write(
        root.join("host.mjs"),
        r#"
import register from './extension.mts';
const handlers = {};
register({ on(name, fn) { handlers[name] = fn; } });
const ctx = {sessionManager: {getSessionId: () => 'pi-fixture'}, isIdle: () => true, hasPendingMessages: () => false};
for (const name of ['session_start','before_agent_start','agent_start','agent_start','agent_settled','agent_settled']) {
  handlers[name]({}, ctx);
}
"#,
    )?;
    let mut node = Command::new("node");
    node.args(["--no-warnings", "--experimental-strip-types", "host.mjs"]);
    assert!(run(root, &bridge, node, Some(&Value::Null))?.is_empty());
    let events = Bridge::drain(bridge.dir.path());
    assert!(events.iter().all(|s| s.source == Some(Tool::Pi)));
    assert_eq!(
        events.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [Kind::SessionStart, Kind::UserPromptSubmit, Kind::Stop]
    );
    let pi = snapshot(root, Tool::Pi)?;
    assert_eq!(pi["latest"]["event"], "Stop");
    assert_eq!(pi["latest"]["outcome"], "Queued");
    assert!(!root.join(".codex-hook-status.json").exists());
    Ok(())
}

fn snapshot(root: &Path, tool: Tool) -> anyhow::Result<Value> {
    let raw = fs::read_to_string(root.join(format!(".{}-hook-status.json", tool.command())))?;
    for marker in [SESSION, "pi-fixture", "private-marker", PREFIX] {
        assert!(!raw.contains(marker));
    }
    assert!(raw.len() <= 256);
    Ok(serde_json::from_str(&raw)?)
}
