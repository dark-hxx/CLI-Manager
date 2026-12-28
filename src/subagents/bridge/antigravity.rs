//! Passive responses are required even when the application is closed. Never
//! wait for a stalled stdin writer or read files named by an observation.
use super::*;
use std::ffi::OsString;

const LIMIT: usize = 2 * 1024 * 1024;

pub(super) fn handle(event: &str, args: &[OsString]) {
    let reply = match event {
        "Stop" => r#"{"decision":"stop"}"#,
        "PreToolUse" => r#"{"decision":"ask"}"#,
        _ => "{}",
    };
    {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{reply}");
        let _ = stdout.flush();
    }
    if !matches!(event, "Stop" | "SessionStart" | "PreInvocation") {
        return;
    }
    match (args, std::env::var("WSL_DISTRO_NAME")) {
        ([], Err(std::env::VarError::NotPresent)) => {}
        ([flag, distro], Ok(actual))
            if flag == "--agy-wsl-distro"
                && crate::settings::native::wsl::valid(&actual)
                && distro
                    .to_str()
                    .is_some_and(|d| d.eq_ignore_ascii_case(&actual)) => {}
        _ => return,
    }
    let Ok(key) = std::env::var(KEY) else {
        return;
    };
    let name = event.to_owned();
    let (finish, wait) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new().spawn(move || {
        if let Some(path) = managed_inbox(&key, Some(Tool::Agy)) {
            let event = bounded_input().and_then(|bytes| adapt(Tool::Agy, &name, &bytes));
            diagnostic::dispatch(Tool::Agy, &path, event);
        }
        let _ = finish.send(());
    });
    if worker.is_ok() {
        let _ = wait.recv_timeout(Duration::from_millis(800));
    }
}

// Reserve the remaining part of the 800 ms ceiling for delivery and diagnostics.
// A late reader has no access to the channel and cannot enqueue a stale event.
fn bounded_input() -> Result<Vec<u8>, Outcome> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(read_input(LIMIT));
        })
        .map_err(|_| Outcome::Input)?;
    rx.recv_timeout(Duration::from_millis(600))
        .map_err(|err| match err {
            std::sync::mpsc::RecvTimeoutError::Timeout => Outcome::InputTimeout,
            std::sync::mpsc::RecvTimeoutError::Disconnected => Outcome::Input,
        })?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    conversation_id: String,
    #[serde(alias = "hook_event_name")]
    hook_event_name: Option<String>,
    transcript_path: Option<String>,
    fully_idle: Option<bool>,
    termination_reason: Option<String>,
    error: Option<String>,
}

pub(super) fn observe(name: &str, bytes: &[u8]) -> Result<Signal, Outcome> {
    if bytes.len() > LIMIT {
        return Err(Outcome::TooLarge);
    }
    let input: Input = serde_json::from_slice(bytes).map_err(|_| Outcome::Invalid)?;
    let id = input.conversation_id.to_ascii_lowercase();
    if !crate::session_history::valid_id(&id)
        || input
            .hook_event_name
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty() && s != name)
    {
        return Err(Outcome::Invalid);
    }
    if let Some(path) = input
        .transcript_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let path = path.replace('\\', "/").to_ascii_lowercase();
        let parent = path
            .strip_suffix("transcript.jsonl")
            .or_else(|| path.strip_suffix("transcript_full.jsonl"))
            .ok_or(Outcome::Filtered)?;
        if parent.split('/').any(|s| s == "..")
            || !parent.ends_with(&format!(
                "/antigravity-cli/brain/{id}/.system_generated/logs/"
            ))
        {
            return Err(Outcome::Filtered);
        }
    }
    let kind = match name {
        "SessionStart" => Kind::SessionStart,
        "PreInvocation" => Kind::UserPromptSubmit,
        "Stop" if input.fully_idle == Some(true) => {
            if input.error.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                Kind::StopFailure
            } else {
                match input
                    .termination_reason
                    .as_deref()
                    .ok_or(Outcome::Invalid)?
                {
                    "NO_TOOL_CALL" | "TERMINAL_STEP_TYPE" | "INJECTED_RESPONSE" | "model_stop" => {
                        Kind::Stop
                    }
                    "USER_CANCELED" => Kind::Interrupt,
                    "ERROR"
                    | "MAX_INVOCATIONS"
                    | "MAX_FORCED_INVOCATIONS"
                    | "MAX_TOKEN_BUDGET_EXCEEDED"
                    | "TERMINAL_CUSTOM_HOOK"
                    | "error"
                    | "max_steps_exceeded" => Kind::StopFailure,
                    _ => return Err(Outcome::Filtered),
                }
            }
        }
        "Stop" if input.fully_idle == Some(false) => return Err(Outcome::Filtered),
        _ => return Err(Outcome::Invalid),
    };
    Ok(Signal {
        source: Some(Tool::Agy),
        kind,
        switched: false,
        parent: id,
        agent: None,
        role: None,
        goal: None,
        sent: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Outcome::Invalid)?
            .as_micros()
            .try_into()
            .map_err(|_| Outcome::Invalid)?,
    })
}

#[test]
fn bounded_input_never_forwards_tool_or_error_text() {
    let mut input = serde_json::json!({"conversationId":"018f0012-aaaa-4000-8181-0123456789ab","fullyIdle":true,"terminationReason":"model_stop","error":"private error","toolCall":"x".repeat(MAX_BYTES+1)});
    let signal = observe("Stop", input.to_string().as_bytes()).unwrap();
    assert_eq!(signal.kind, Kind::StopFailure);
    assert!(serde_json::to_string(&signal).unwrap().len() < 512);
    input["transcriptPath"] = false.into();
    assert!(matches!(
        observe("Stop", input.to_string().as_bytes()),
        Err(Outcome::Invalid)
    ));
    assert!(matches!(
        observe("Stop", &vec![b' '; LIMIT + 1]),
        Err(Outcome::TooLarge)
    ));
    let active = br#"{"conversationId":"018f0012-aaaa-4000-8181-0123456789ab","fullyIdle":false}"#;
    assert!(matches!(observe("Stop", active), Err(Outcome::Filtered)));
}
