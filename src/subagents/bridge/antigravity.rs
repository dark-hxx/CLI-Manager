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
    #[serde(alias = "root_conversation_id")]
    root_conversation_id: Option<String>,
    #[serde(alias = "parent_conversation_id")]
    parent_conversation_id: Option<String>,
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
    let root = input
        .root_conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let parent = input
        .parent_conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if root.is_some_and(|root| !root.eq_ignore_ascii_case(&id))
        || (root.is_none() && parent.is_some_and(|parent| !parent.eq_ignore_ascii_case(&id)))
    {
        return Err(Outcome::Filtered);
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
                    | "error"
                    | "max_steps_exceeded" => Kind::StopFailure,
                    // Antigravity /swarm 的 swarm_wait_check 等内置 Hook 正常挂起时发出
                    // TERMINAL_CUSTOM_HOOK，并非执行失败，归入忽略分支。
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

#[test]
fn filters_swarm_children_and_ignores_terminal_custom_hook_without_error() {
    let conv = "018f0012-aaaa-4000-8181-0123456789ab";
    let root = "018f0012-bbbb-4000-8181-0123456789cd";
    let parent = "018f0012-cccc-4000-8181-0123456789ef";

    // TERMINAL_CUSTOM_HOOK 且 error 缺失或为空时应忽略，不报执行失败。
    for error in [None, Some("")] {
        let mut payload = serde_json::json!({
            "conversationId": conv,
            "fullyIdle": true,
            "terminationReason": "TERMINAL_CUSTOM_HOOK",
        });
        if let Some(err) = error {
            payload["error"] = err.into();
        }
        assert!(matches!(
            observe("Stop", payload.to_string().as_bytes()),
            Err(Outcome::Filtered)
        ));
    }

    // TERMINAL_CUSTOM_HOOK 但携带非空 error 时仍按失败上报。
    let hook_err = serde_json::json!({
        "conversationId": conv,
        "fullyIdle": true,
        "terminationReason": "TERMINAL_CUSTOM_HOOK",
        "error": "hook failed",
    });
    assert_eq!(
        observe("Stop", hook_err.to_string().as_bytes())
            .unwrap()
            .kind,
        Kind::StopFailure
    );

    // Swarm Worker / 子代理（rootConversationId != conversationId）全部事件均应过滤。
    for event in ["SessionStart", "PreInvocation", "Stop"] {
        let payload = serde_json::json!({
            "conversationId": conv,
            "rootConversationId": root,
            "fullyIdle": true,
            "terminationReason": "ERROR",
        });
        assert!(matches!(
            observe(event, payload.to_string().as_bytes()),
            Err(Outcome::Filtered)
        ));
    }

    // 缺少 rootConversationId 但 parentConversationId != conversationId 时也应过滤。
    let child_only_parent = serde_json::json!({
        "conversationId": conv,
        "parentConversationId": parent,
        "fullyIdle": true,
        "terminationReason": "NO_TOOL_CALL",
    });
    assert!(matches!(
        observe("Stop", child_only_parent.to_string().as_bytes()),
        Err(Outcome::Filtered)
    ));

    // 顶层会话（rootConversationId 与 conversationId 仅大小写不同）及顶层分叉会话应放行。
    let top_case = serde_json::json!({
        "conversationId": conv,
        "rootConversationId": conv.to_ascii_uppercase(),
        "fullyIdle": true,
        "terminationReason": "NO_TOOL_CALL",
    });
    assert_eq!(
        observe("Stop", top_case.to_string().as_bytes())
            .unwrap()
            .kind,
        Kind::Stop
    );

    let top_fork = serde_json::json!({
        "conversationId": conv,
        "rootConversationId": conv,
        "parentConversationId": parent,
    });
    assert_eq!(
        observe("PreInvocation", top_fork.to_string().as_bytes())
            .unwrap()
            .kind,
        Kind::UserPromptSubmit
    );
}
