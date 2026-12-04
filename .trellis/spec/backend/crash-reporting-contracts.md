# Crash Reporting Contracts

## Scope

CLI-Manager must keep crash diagnostics in an independent rolling file under
`~/.cli-manager/logs/crash.log`. Normal application logs remain in
`cli-manager.log` / `cli-manager-dev.log`.

## Capture paths

| Failure path | Required record |
|---|---|
| Rust panic, including release `panic = "abort"` | Panic payload, source location, thread, forced backtrace, runtime context |
| React render failure | Error/stack, component stack, window state, recent breadcrumbs |
| Uncaught browser error | Error/stack, URL, line/column, window state, recent breadcrumbs |
| Unhandled promise rejection | Rejection/stack, window state, recent breadcrumbs |
| Bootstrap dynamic-import failure | Error/stack before React mounts |
| WebGL context loss | Rendering-context event and active operation context |
| Native/WebView/OS termination that bypasses handlers | On the next launch, emit `unclean_exit_detected` from the durable runtime marker |
| PTY daemon panic or abnormal termination | Use the same crash file with `processRole="pty-daemon"` |

An unclean-exit record is evidence that the normal Tauri `Exit` event did not
run. It must not claim a definite software crash because forced termination,
power loss, and OS shutdown have the same observable boundary.

## Runtime context

The durable marker is refreshed periodically and when the frontend enters a
diagnostically important operation. At minimum it covers:

- file preview path, extension, size, preview kind, and project;
- terminal/session creation, shell, project/worktree, pane/split state, and a
  length-limited/redacted startup-command summary;
- PTY exit/error status and exit code;
- focused/background/minimized-to-tray observable state via focus and document
  visibility;
- the latest 50 bounded breadcrumbs.

The reporter must never record terminal input, file contents, environment
variable values, tokens, passwords, secrets, or API keys. Payload and stack
sizes are bounded in both the frontend and backend.

## Lifecycle and concurrency

- Debug and release processes use different runtime-marker names because an
  installed app and `tauri dev` can run together against the same data path.
- Main-app and PTY-daemon records carry different `processRole` values.
- A live PID marker must not be classified as an unclean exit.
- The normal Tauri `Exit` event removes only the current process marker.
- A panic leaves the marker in place and also attempts an immediate synchronous
  crash-log write.
- If the primary crash writer is unavailable during panic handling, write a
  distinct `crash-emergency-*.log` file.
- Crash logs reuse the existing 10 MiB rolling writer and seven-day archive
  retention behavior.
- Normal context IPC updates are sanitized in memory, coalesced to the latest
  value, and persisted by one blocking worker. Disk waits do not hold the marker
  mutex; no unbounded queue of breadcrumb payloads or writers is allowed.
- Frontend error writes have four admission slots and one owned I/O gate.
  Overload returns `crash_report_queue_full`; cancellation does not release an
  active worker's slot early. Panic/emergency writes retain their sync path.
- Graceful stop does not wait for the persistence gate. Writers check stop both
  before and after writing so late writes cannot recreate a graceful marker.

## Native memory evidence

- The existing 15-second native heartbeat records optional `nativeMemory` in
  runtime markers and crash events; recovered events retain it under
  `previousRuntime`. Old markers without this field remain readable.
- Windows `GetPerformanceInfo` commit total/limit/peak are pages, multiplied by
  `PageSize` into bytes with checked arithmetic. Available commit is a saturating
  limit-minus-total, not physical RAM availability.
- `GetProcessMemoryInfo` records only the current PID's private commit and
  working-set bytes. No process enumeration, command lines or terminal contents.
- Every sample includes `sampledAtMs`, availability status and nullable system/
  process measurements. Failed or unsupported counters never fabricate zero.
- A marker may lack a sample before its first heartbeat. This evidence is
  diagnostic, not an OOM/leak cure, and does not require frontend polling.

## WebView process failure recovery

- `app::webview_supervisor::install` subscribes every WebView window to
  WebView2 `ProcessFailed` in Rust during `setup`. Recovery must not depend on
  the frontend, because the frontend is what died.
- Browser process exit restarts the whole app: daemon sessions survive and are
  re-attached. Main-frame renderer exit reloads that window; more than 3 reloads
  in 5 minutes escalates to an app restart. Other kinds (GPU/utility/frame
  exits) are only logged and recorded.
- Main-frame renderer unresponsive (`RenderProcessUnresponsive`) keeps the
  process alive and is re-raised every few seconds while the hang lasts. One
  report only starts a per-window streak; once the streak lasts 10 s (reports
  more than 45 s apart restart it) a native Yes/No asks whether to restart the
  UI. Yes restarts the app as a user-confirmed recovery (no crash-loop prompt,
  no commit wait: the hung tree only frees memory when this process exits);
  No snoozes the question for 60 s. Reload is not used because it may not
  revive a hung renderer.
- Each failure writes a `webview_process_failed` crash event with kind, reason,
  exit code, process description, action (`restart`/`reload`/`ask_restart`/
  `observe`) and native memory at the event. Restarts write
  `webview_recovery_restart` (with `confirmedByUser` and the suppressed-error
  count).
- Only the first window report of one browser crash enters recovery. While the
  frontend is unavailable, main-window close and tray quit exit from Rust
  (`exit_without_frontend`) instead of waiting for JS, and `tauri_runtime_wry`
  error records (every event delivered to the closed WebView fails with a
  `WebView2 error`) are dropped by the log filter and only counted, so they
  cannot roll the crash evidence out of `cli-manager.log`.
- While the frontend is nominally alive, tray quit and main-window close arm a
  Windows-only ack watchdog before handing the request to JS. The JS handlers
  call `app_frontend_ack` first thing; no ack within 5 s (and the main window
  still exists) records `webview_frontend_unresponsive` and a native Yes/No
  offers a force quit through `exit_without_frontend`. At most one hang prompt
  (unresponsive or force quit) is open at a time.
- The tray menu has a frontend-independent "重新加载界面" entry. It first asks a
  native Yes/No on a worker thread (reload re-initializes the tab layout; the
  tray callback runs on the UI thread and must not host a modal loop), then
  reloads the main window, or restarts the UI instead when the main window is
  in an active unresponsive streak. It does nothing while recovery already owns
  the frontend and writes `webview_manual_reload`.
- Before restarting, wait up to 5 s for at least 1 GiB of available commit.
  If it is still short, a native `MessageBoxW` offers Retry/Cancel. After 2
  restarts within 10 minutes, ask Yes/No before restarting again. Missing
  counters do not block a restart.
- Restart history and a one-time notice live in `webview-recovery[-dev].json`
  under the log directory. A corrupt file counts as empty. The new frontend
  takes the notice once through `app_take_recovery_notice`.

## Scenario matrix

The capture behavior is independent of window focus, current/deep split pane,
normal/minimized/tray state, single/multiple sessions and Workspans, focus mode,
local PowerShell/CMD/Pwsh vs WSL/Bash, main repo vs Worktree (including a missing
Worktree path), and Claude/Codex hook installed/partial/not installed. Hook
availability enriches terminal state but is not required for crash capture.

## Validation

- `npx tsc --noEmit`
- `cargo check`
- Rust unit tests for marker naming, payload bounding, rolling writer behavior,
  and unclean-marker recovery
- Manual: trigger a React render error and confirm one JSON line in `crash.log`
- Manual: terminate the app process, relaunch, and confirm
  `unclean_exit_detected` includes the last file/terminal activity
- Manual: exit through tray/window cleanup and confirm no false unclean-exit
  record on the next launch
- Manual (Windows, no other CLI-Manager instance running — dev and release share
  the WebView2 user data folder and therefore the browser process): kill the
  app's `msedgewebview2.exe` browser process (command line without `--type=`)
  and confirm the app restarts and shows the recovery notice
- Manual: run `while(true){}` in the main window devtools console, click the
  window, and confirm the unresponsive prompt appears after roughly 25–30 s;
  with the renderer still hung, tray quit offers a force quit after 5 s
