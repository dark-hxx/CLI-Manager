//! Last callback per CLI across this app's channels, not a receipt from a specific tab.
//! Only closed enums and a timestamp may cross this boundary. No raw errors or payloads.
use super::*;
use crate::local_fs::local_drive_metadata;
use std::io::{self, ErrorKind};

// No path component comes from argv, stdin, the CLI Home or the session.
fn file(tool: Tool) -> Option<&'static str> {
    Some(match tool {
        Tool::Claude => ".claude-hook-status.json",
        Tool::Codex => ".codex-hook-status.json",
        Tool::Kimi => ".kimi-hook-status.json",
        Tool::Pi => ".pi-hook-status.json",
        Tool::Grok => ".grok-hook-status.json",
        Tool::Agy => ".agy-hook-status.json",
        Tool::OpenCode => ".opencode-hook-status.json",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Outcome {
    Queued,
    QueuedAfterRetry,
    Filtered,
    Input,
    InputTimeout,
    Invalid,
    TooLarge,
    CodexTooLarge,
    Expired,
    Busy,
    Denied,
    WriteFailed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    latest: Record,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_failure: Option<Record>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    at_ms: i64,
    event: Option<Kind>,
    outcome: Outcome,
}

impl Record {
    fn failed(&self) -> bool {
        !matches!(
            self.outcome,
            Outcome::Queued | Outcome::QueuedAfterRetry | Outcome::Filtered
        )
    }
}

// Only retry an unsuccessful atomic enqueue. Never rerun a CLI or a hook script.
pub(super) fn dispatch(tool: Tool, path: &Path, result: Result<Signal, Outcome>) {
    match result {
        Ok(signal) => {
            let outcome = deliver(|| send(path, &signal));
            record(tool, Some(signal.kind), outcome);
        }
        Err(outcome) => record(tool, None, outcome),
    }
}

fn deliver(mut attempt: impl FnMut() -> io::Result<()>) -> Outcome {
    for retry in [false, true] {
        match attempt() {
            Ok(()) => {
                return if retry {
                    Outcome::QueuedAfterRetry
                } else {
                    Outcome::Queued
                };
            }
            Err(e) => match e.kind() {
                ErrorKind::WouldBlock
                | ErrorKind::Interrupted
                | ErrorKind::TimedOut
                | ErrorKind::AlreadyExists => {
                    if retry {
                        return Outcome::Busy;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
                ErrorKind::NotFound => return Outcome::Expired,
                ErrorKind::PermissionDenied => return Outcome::Denied,
                _ => return Outcome::WriteFailed,
            },
        }
    }
    unreachable!()
}

fn read(path: &Path) -> Option<Snapshot> {
    local_drive_metadata(path).filter(|m| m.is_file() && m.len() <= 256)?;
    serde_json::from_reader(open_regular(path).ok()?.take(257)).ok()
}

pub(crate) fn latest(tool: Tool) -> Option<Snapshot> {
    read(&crate::model::data_dir().ok()?.join(file(tool)?))
}

pub(super) fn record(tool: Tool, event: Option<Kind>, outcome: Outcome) {
    if let Ok(root) = crate::model::data_dir() {
        let _ = save(
            &root,
            tool,
            Record {
                at_ms: jiff::Timestamp::now().as_millisecond(),
                event,
                outcome,
            },
        );
    }
}

fn save(root: &Path, tool: Tool, latest: Record) -> io::Result<()> {
    if !local_drive_metadata(root).is_some_and(|m| m.is_dir()) {
        return Ok(());
    }
    let Some(name) = file(tool) else {
        return Ok(());
    };
    let path = root.join(name);
    let old = read(&path);
    let replace = old.is_some();
    // A later successful callback must not erase the only clue about an intermittent failure.
    let previous_failure = if latest.failed() {
        None
    } else {
        old.and_then(|old| {
            if old.latest.failed() {
                Some(old.latest)
            } else {
                old.previous_failure
            }
        })
    };
    let snapshot = Snapshot {
        latest,
        previous_failure,
    };
    let mut staged = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut staged, &snapshot)?;
    staged.flush()?;
    if replace {
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    Ok(())
}

pub(crate) fn status(ui: &Workspace, p: Theme, tool: Tool, snapshot: Option<&Snapshot>) -> Div {
    let Some(snapshot) = snapshot else {
        return text(
            ui.t("最近回调 · 暂无本机记录", "Last callback · No local record"),
            12.,
            p.sub,
        );
    };
    let color = match snapshot.latest.outcome {
        Outcome::Queued | Outcome::QueuedAfterRetry => p.green,
        Outcome::Filtered => p.sub,
        _ => p.red,
    };
    let latest = label(
        ui,
        tool,
        &snapshot.latest,
        ui.t("最近回调（本机）", "Last local callback"),
    );
    col().gap(px(4.)).child(text(latest, 12., color)).when_some(
        snapshot.previous_failure.as_ref(),
        |line, last| {
            line.child(text(
                label(ui, tool, last, ui.t("上次失败", "Previous failure")),
                12.,
                p.sub,
            ))
        },
    )
}

fn label(ui: &Workspace, tool: Tool, s: &Record, title: &str) -> String {
    use Outcome::*;
    let message = match s.outcome {
        Queued => ui.t("已投递", "Queued"),
        QueuedAfterRetry => ui.t("重试后已投递", "Queued after retry"),
        Filtered => ui.t("已按规则忽略", "Filtered"),
        InputTimeout => ui.t("等待输入超时", "Input timed out"),
        Input => ui.t("无法读取输入", "Input read failed"),
        Invalid => ui.t("事件格式无效", "Invalid event"),
        CodexTooLarge => ui.t("输入超过 16 MiB", "Input over 16 MiB"),
        TooLarge if tool == Tool::Agy => ui.t("输入超过 2 MiB", "Input over 2 MiB"),
        TooLarge => ui.t("输入超过 256 KiB", "Input over 256 KiB"),
        Expired => ui.t(
            "通道失效，请重开终端",
            "Channel expired. Reopen the terminal.",
        ),
        Busy => ui.t("重试后队列仍忙", "Queue busy after retry"),
        Denied => ui.t("无投递权限", "Write denied"),
        WriteFailed => ui.t("无法写入队列", "Queue write failed"),
    };
    let time = jiff::Timestamp::from_millisecond(s.at_ms)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();
    let event = s
        .event
        .map(|k| match (tool, k) {
            (Tool::Kimi, Kind::UserPromptSubmit) => " · TurnStarted".to_owned(),
            (Tool::Kimi, Kind::PostToolUse) => " · PermissionResult".to_owned(),
            (Tool::Agy, Kind::UserPromptSubmit) => " · PreInvocation".to_owned(),
            _ => format!(" · {k:?}"),
        })
        .unwrap_or_default();
    format!("{title} · {time}{event} · {message}")
}

#[test]
fn transient_failures_retry_once_and_terminal_errors_do_not_retry() {
    for (error, second, expected, calls) in [
        (ErrorKind::WouldBlock, None, Outcome::QueuedAfterRetry, 2),
        (
            ErrorKind::Interrupted,
            Some(ErrorKind::TimedOut),
            Outcome::Busy,
            2,
        ),
        (ErrorKind::PermissionDenied, None, Outcome::Denied, 1),
        (ErrorKind::NotFound, None, Outcome::Expired, 1),
    ] {
        let mut count = 0;
        let outcome = deliver(|| {
            count += 1;
            if count == 1 {
                Err(error.into())
            } else {
                second.map_or(Ok(()), |kind| Err(kind.into()))
            }
        });
        assert_eq!((outcome, count), (expected, calls));
    }
}

#[test]
fn callback_files_are_independent_and_filtering_is_not_failure() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let tools = [
        Tool::Claude,
        Tool::Codex,
        Tool::Kimi,
        Tool::Pi,
        Tool::Grok,
        Tool::Agy,
        Tool::OpenCode,
    ];
    for (i, tool) in tools.into_iter().enumerate() {
        for outcome in [Outcome::Busy, Outcome::Filtered, Outcome::Queued] {
            save(
                root.path(),
                tool,
                Record {
                    at_ms: i as i64,
                    event: None,
                    outcome,
                },
            )?;
        }
    }
    for (i, tool) in tools.into_iter().enumerate() {
        let saved = read(&root.path().join(file(tool).unwrap())).unwrap();
        assert_eq!(saved.latest.at_ms, i as i64);
        let previous = saved.previous_failure.unwrap();
        assert_eq!(previous.at_ms, i as i64);
        assert_eq!(previous.outcome, Outcome::Busy);
    }
    assert!(file(Tool::Cmd).is_none());
    Ok(())
}

#[test]
fn snapshots_never_replace_foreign_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join(file(Tool::Codex).unwrap());
    fs::write(&path, b"unrelated")?;
    let snapshot = Record {
        at_ms: 1,
        event: None,
        outcome: Outcome::Invalid,
    };
    assert!(save(root.path(), Tool::Codex, snapshot).is_err());
    assert_eq!(fs::read(path)?, b"unrelated");
    Ok(())
}

#[test]
fn successful_callbacks_retain_only_the_most_recent_failure() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    for (index, outcome) in [
        Outcome::Invalid,
        Outcome::Busy,
        Outcome::Queued,
        Outcome::QueuedAfterRetry,
    ]
    .into_iter()
    .enumerate()
    {
        save(
            root.path(),
            Tool::Codex,
            Record {
                at_ms: index as i64,
                event: Some(Kind::Stop),
                outcome,
            },
        )?;
    }
    let path = root.path().join(file(Tool::Codex).unwrap());
    let saved = read(&path).unwrap();
    assert_eq!(saved.previous_failure.unwrap().outcome, Outcome::Busy);
    assert_eq!(saved.latest.outcome, Outcome::QueuedAfterRetry);
    assert!(path.metadata()?.len() <= 256);
    Ok(())
}
