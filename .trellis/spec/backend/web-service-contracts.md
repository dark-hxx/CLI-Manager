# Web Service Contracts

## 1. Scope / Trigger

- Applies to `apps/server`, `apps/web` / `apps/web-tap` transport calls, shared browser primitives under `src/shared`, and `crates/web-protocol`.
- The desktop Device WebSocket adapter may run in the sibling `cli-manager-web-daemon` process. The daemon-to-Tauri loopback protocol is an internal transport; browser and server contracts remain unchanged.
- Trigger this contract when changing Web authentication, pairing, HTTP routes, WebSocket frames, SQLite tables, event sequence handling, or operation states.
- The Web service is a single-process Rust modular monolith. Desktop remains authoritative for projects, files, Git, CLI execution, Hook state, and final operation results.

## 2. Signatures

### HTTP

| Method | Route | Contract |
|---|---|---|
| GET | `/api/health` | Public service health |
| GET | `/api/auth/status` | Optional Cookie -> authentication state (`trustedNetwork` is `true` only when authenticated and `trusted_network` is enabled; unauthenticated callers always receive `false`) |
| POST | `/api/auth/login` | `{username,password}` -> session Cookie + auth status (`trustedNetwork` reflects server config) |
| POST | `/api/auth/logout` | Revokes current session Cookie |
| GET | `/api/devices` | Authenticated paired devices |
| POST | `/api/pairing/claim` | `{code}` -> claimed device |
| GET | `/api/history` | `deviceId,limit,offset` -> cached summaries |
| POST | `/api/operations` | Creates/idempotently returns an enabled conversation or management operation |
| GET | `/api/operations/{id}` | Returns one user-owned operation |
| GET | `/tap/` or `/tap/s/{sessionId}` | Optional Tap SPA; session links never bypass authenticated inventory |

`terminal.transcript` is a read-only operation with capability `terminal.transcript`:

```typescript
// POST /api/operations with the usual owned deviceId and idempotencyKey
{ kind: "terminal.transcript", payload: { projectId, worktreeId?, sessionId, before?, includeDetails?: boolean, revision?: string } }
// result (PTY sessionId is not the CLI's conversation ID)
{ available: boolean, reason?: "unbound" | "missing" | "unsupported",
  cliSessionId?: string, revision?: string, epoch?: string, unchanged?: boolean, start: number, total: number,
  messages: Array<{ id: string, role: "user" | "assistant" | "tool", text: string,
    truncated?: boolean, at?: string, model?: string, partsTruncated?: boolean,
    parts?: Array<{ id: string, kind: "text" | "tool_call" | "tool_result" | "reasoning",
      text: string, toolName?: string, callId?: string, truncated?: boolean }> }> }
```

`terminal.skills` is a read-only operation with its own `terminal.skills` capability:

```typescript
{ kind: "terminal.skills", payload: { projectId, worktreeId?, sessionId } }
// Host-owned exact PTY/CLI binding; source is claude or codex.
{ available: boolean, reason?: "unbound" | "unsupported", source?: "claude" | "codex",
  skills: Array<{ name: string, state: "available", description: string }> }
```

### WebSocket

- Browser: `/ws/browser?afterSequence=<i64>`; authenticated by browser session Cookie and exact Origin.
- Device: `/ws/device`; first text frame must be `DeviceToServerFrame::Hello` within 10 seconds.
- Shared JSON types are owned by `crates/web-protocol/src/lib.rs`; fields use camelCase, frame/status tags use snake_case.

### Tauri desktop adapter

| Command | Contract |
|---|---|
| `web_device_get_status` | Returns non-secret profile, connection, pairing, queue, and error state |
| `web_device_save_profile` | Saves `serverUrl`, `name`, and `autoStart`; preserves the channel-specific stable `clientId` |
| `web_device_start/stop/restart` | Controls the Rust-owned device worker independently of React lifecycle |
| `web_device_create_pairing/clear_pairing` | Creates a short-lived code or revokes the credential and rotates `clientId` |
| `web_device_take_operations` | Returns the bounded, deduplicated desktop operation queue |
| `web_device_publish_history` | Publishes bounded history summaries plus a workspace snapshot; `workspace` contains desktop groups, projects, Worktrees, and their display cwd for authenticated device owners. IDs remain opaque |
| `web_device_validate_context` | Canonicalizes native/WSL roots and rejects a `cwd` outside the registered project or Worktree |
| `web_device_operation_accepted/running/completed` | Emits device-authoritative operation state frames |
| `web_server_get_status` | Returns managed Web service state, effective URL, Origin, network exposure flag, `adminUsername`, `preferredInterface`, `bindIpMissing`, and `suggestedRebindIp` |
| `web_server_save_config` | Persists startup mode, validated local-interface bind, `preferredInterface`, port, Origin, and admin username; optional password is stored in the native credential store |
| `web_server_start/stop/restart` | Manually controls the embedded Web service without requiring `npm` or a visible console; emits `web-server-status-changed` on transitions |
| `web_remote_enable_local` | Serialized Local Mode orchestrator (`spawn_blocking`): enforces first-time explicit admin password (`admin_password_required` when `!configured` and blank), saves config/credential, starts embedded server with atomic `LocalAutoPair`, syncs local loopback `WebDeviceProfile` (`serverUrl`, `publicAccessUrl`, `trustedNetwork`, `autoStart`, `name`, `uploadWallpaper`), restarts local device bridge (bounded 500ms handshake wait), and rolls back config/password/newly-minted token on startup failure |
| `web_remote_disable_local` | Serialized Local Mode stop (`spawn_blocking`): stops `web_device` only when the saved `WebDeviceProfile.serverUrl` targets loopback (preserving standalone remote `wss://` profiles), then stops the embedded server |

### SQLite

- Migration owner: `apps/server/migrations/`.
- `devices.workspace_snapshot_json` stores the latest accepted `WorkspaceSnapshot` as one atomic JSON document. Project/Worktree cwd is retained for terminal identification, but only authenticated users with ownership of the requested device can retrieve it; the snapshot must not contain environment variables, startup commands, SSH credentials, identity paths, or provider secrets.
- `devices.id` remains the connection key and stores the effective software `clientId`; `devices.machine_id` groups software instances on one computer and `devices.client_kind` distinguishes `development` from `release`.
- Migration SQL files must use LF. Before SQLx validation, startup may rewrite an applied migration checksum only when it exactly matches the same embedded SQL with the alternate LF/CRLF representation; any other checksum mismatch must remain an error.
- Required uniqueness: browser token hash, pairing code hash, `(device_id, stream)` cursor, `(user_id, idempotency_key)` operation, browser event sequence.
- Startup must mark persisted devices offline before accepting new connections.
- Finished `terminal.transcript` operations, with their `operation.updated` browser events, are deleted two minutes after completion; events are selected by the IDs of the operations being deleted, so a transcript operation still waiting or running keeps all of its events. Pruning runs when a new transcript operation arrives, at most once per 30 seconds; other operation kinds keep their existing retention.
- Retention runs outside the HTTP read critical path in bounded transactions. Partial JSON-expression indexes cover operation IDs and per-device workspace snapshots; cleanup must not scan historical payloads while holding a writer. Authentication reads never await optional activity metadata writes; only due, scoped sessions schedule a globally single-flight update, without weakening expiry/ownership/scope checks.

## 3. Contracts

### Optional Tap client and native transcript

- `/` remains Classic Web; `/tap/` has its own Vite app and SPA fallback. `/tap/assets/*` misses return 404, never either client's HTML. Unknown `/api/*` remains JSON 404. `web:build` builds Classic first, then Tap to `apps/web/dist/tap`; Tauri/portable consume that same dist root. A Classic-only workspace build deletes nested output, so packaging must use the root script.
- Tauri maps the complete Tap source directory (`../apps/web/dist/tap`) to `apps/web/dist/tap`, without a glob. Mapped glob entries flatten to file names; they must not replace the directory mapping or `assets/`, `fonts/`, and future nested resources disappear after installation. Validate the actual NSIS resource tree and file contents against the built dist, not only a successful build or source-tree HTTP response. Do not change production installs or network settings to make a packaging smoke test pass.
- Tap sidebar and session picker preserve workspace group hierarchy (`parentId`/`groupId`) and mixed sibling `sortOrder`; same-name projects keep distinct IDs and display paths for disambiguation. Search retains ancestor groups and matching projects without sessions. Orphan groups fall back to root, cyclic parent edges are broken without losing registered projects, and collapse state is scoped to account/device. Session ownership and start requests remain keyed by project/worktree IDs, never display names or cwd.
- Tap sidebar defaults to expanding only live-terminal projects and their ancestor groups, while keeping the currently viewed session reachable. Empty inventory defaults to collapsed; explicit user expansion choices survive status refresh, and search expansion is temporary. Project icons/arrows/counts must not shrink or inherit text truncation; long names/paths only truncate inside their own label container.
- Both clients reuse the Cookie, device ownership/mobile scope, existing PTY and operation state machine. Shared browser HTTP/socket/types/stream/image primitives live in `src/shared`; Classic compatibility exports retain its directory-cache and file-operation side effects. No client imports the other's app model or view components.
- Tap sends registered project/Worktree IDs to `project.start`, then attaches the returned native PTY ID. Chat submission stays PTY input, not `conversation.start/prompt`; native permissions remain in the CLI. Browser detach and mounted-terminal eviction never close the process. Close confirmation freezes the account/device/session ID and displayed title when opened; a late project start or session switch must not retarget it.
- Transcript host resolves the current local project/Worktree and PTY tuple. SSH, remote handoff and non-PTY sessions are rejected. Only the exact host-owned `cliSessionId` may be read; match history source/CLI ID/canonical cwd, then revalidate the binding and root after asynchronous history I/O. Codex filename discovery bypasses the history directory cache and other transcript bodies, reusing the exact UUID native/WSL locator. Evict a cached locator whose file disappeared before renewing its lease, then locate the current exact file; duplicate IDs remain unavailable. Never substitute the latest session in a directory. Only Claude/Codex is supported in this operation.
- Transcript pages cover at most 40 source messages, `before` is a nonnegative integer ≤10,000,000, and ordinary message text is capped at 4000 UTF-16 code units with a truncation marker. Default requests export only canonical user/assistant text without tool/call metadata. An explicit boolean `includeDetails=true` additionally exports allowlisted tool_call/tool_result/reasoning blocks (including tool-role rows), each ≤4000 UTF-16 units, at most 23 activity blocks and 8000 activity units per source message. Reserve ordinary text independently; verbose tools never consume its budget. Omitted blocks set partsTruncated. Export neither flattened content nor system/metadata/unknown blocks, reasoning signatures or encrypted fields. Oversized call IDs are omitted, never truncated into false identities. Remove a trailing high surrogate at truncation boundaries. JSON UTF-8 pages stay within 512 KiB: shorten from the older edge and adjust start so pagination never skips messages. Existing 700 KiB operation result limit also applies.
- Tap requests detailed transcript pages but accepts text-only replies from older hosts. Tool results never start a user turn; input/output grouping uses only call ID within the same turn, without guessing by tool name or inferring success from output. Process sections and individual activity cards start collapsed, including live output; updates preserve manual expansion. Activity text renders escaped with independent scrolling, and no new execution/approval path is introduced.
- Transcript is demand-loaded only while visible/active. Hosts advertising `terminal.transcript.incremental` use a native bounded JSONL reader, not full `HistorySessionDetail`: unchanged metadata performs zero body I/O, appends preserve model context and source indexes, valid no-newline tails are provisional without duplicates, and truncation/replacement resets the epoch. Recent projections retain ≤40 source rows/1 MiB per cache, at most four caches; incomplete records are limited to 8 MiB and excess is an explicit error, not silent skipping. Two transcript read lanes are independent of the ordered management lane (pending operation IDs remain bounded/deduplicated); PTY commands/output and other management order stay unchanged.
- New Tap coalesces visible updates at 400ms with single-flight/trailing refresh, reuses identical messages/turns, and lazily mounts folded process details while retaining manual state after first expansion. An unchanged revision never replaces messages. Epoch/binding/account/device generations isolate late responses; older pages remain explicit and preserve scroll anchor. A visible-only 5s revision probe renews a 12s host observation lease and recovers dropped hints/final writes after PTY becomes idle; hidden/detached pages stop renewal and observers/caches expire. Legacy full-detail hosts retain output-triggered reads without continuous polling.
- Tap operation requests have an independent 60s deadline covering both creation and polling HTTP in flight. Expiry aborts browser HTTP, releases the caller and ignores late completion without resubmitting input or management actions. Visible incremental transcript reads retain their existing trailing refresh and revision probes.
- Log notifications are `transcript_changed` invalidations, never PTY bytes or ACKs. Native file/parent watch plus metadata fallback only observes leased exact locators and sends no text/path. Device sends only after `HelloOk.capabilities` includes `terminal.transcript.changed` (missing means old server); browser opts in with `/ws/browser?...&transcriptChanges=true`. Server relays only to the paired device owner and matching mobile device scope, and only to opted-in browsers; old browsers never receive unknown frames. New browser/new host on old server can still use bounded 5s revision reads. Unbound/missing/unsupported is an honest read result, not a fabricated conversation. No queue, Push, history-resume or menu automation is implied.
- Tap's Conversation/Terminal switch remains visible without `terminal.transcript`; capability gates reads, not view selection. Old hosts receive a bilingual device-selection/desktop-helper-upgrade explanation. Terminal text reflow must not be presented as a structured conversation. Browser socket ready re-reads the authorized device inventory, including newly paired devices; live device events can add newly authorized IDs. Preserve the explicit mobile `deviceScope` across refresh/pairing, and never auto-select a newly discovered device. Later per-device events win over an older snapshot. Disposed or superseded flights and old account/device generations cannot update state or expire a newer login, including before React effect cleanup commits. Device selection identifies development/release channel and conversation capability so same-name instances remain distinguishable.
- Conversation Markdown retains escaped HTML and safe URLs. Code blocks preserve whitespace, scroll horizontally within their own surface, and provide localized language/fallback labels, copy feedback and collapse controls. Reading typography does not change terminal geometry, PTY ownership or input dispatch.
- Tap keeps at most three terminal mounts. Adjacent same-grid frames coalesce up to 256 KiB of encoded data without crossing reset/grid boundaries. A document-wide scheduler starts one batch per animation frame, yields after three visible batches to waiting hidden work and uses a hidden/stalled-rAF timer fallback. Rendered cursor advances only after xterm's write callback and the final fragment. The browser mirror never answers host terminal queries or resizes a desktop-owned grid. A bounded render queue failure disables that session's input and offers explicit replay. Retry remounts only the failed renderer, never cached siblings; never silently drop output or retry input.
- Draft/selection storage is local and scoped by account/device/session. Account/device changes cancel operations and clear sockets, subscriptions and mounted sensitive content. Delayed input/resize/close callbacks retain their captured account/device/auth generation, even if opaque terminal IDs collide. A disposed workspace HTTP flight must ignore all errors, including a 401 whose headers arrived before aborting its body; it cannot expire a newer scope. Drafts remain local after logout, documented for shared browsers. A session URL is validated against current inventory before restoring; manual reconnect resets selection restoration without resubmitting input.
- Tap `@` completion edits the local draft using existing `file.list`/`file.search` operations with registered project/worktree IDs and relative paths only. Gate both operations on the actual `file.management` capability, never the operation name. No completion request reads file contents, launches a CLI, widens device scope or changes protocol/approval authority.
- File candidate Enter/Tab inserts, arrows select and Esc dismisses; IME confirmation and held Enter must not submit. An empty/loading list consumes plain Enter; explicit send/Ctrl/Meta+Enter retains existing PTY submission. Replace only the caret's token, preserve draft limits/surrounding text, quote space-containing references, hide `.git` files and directories, and cap visible candidates at 80.
- File requests debounce and keep at most one request in flight per composer. A new interaction identity on each draft/context transition isolates dismissals, selections, old results and stale callbacks even when the same query returns later. Capability absence/disconnect/hidden composer gates reads; retry is explicit. The shared viewport owner publishes visual height; individual composers add no global viewport listeners.
- Tap slash completion lists Skills only and never writes a prefix to the PTY or automatically opens/focuses the native terminal. Explicit slash submission also stays in the selected view; native interactions remain available through the explicit terminal/direct-input controls. Skill confirmation replaces only the caret token in the local draft (Claude `/name`, Codex `$name`); sending retains the existing PTY submission path and native permissions.
- Skill discovery uses `terminal.skills`, gated on that exact capability and registered project/worktree/session IDs. The host reuses read-only `agent_capabilities_inspect` with the current exact CLI binding, registered cwd, launch-environment `CODEX_HOME` / `CLAUDE_CONFIG_DIR` before project config root, and launch arguments, then revalidates identity/context after I/O. Native inspection resolves missing roots from its own environment; WSL uses the existing guest cwd/Hook distro resolver and guest environment only. Codex Skill links follow the bounded [Agent diagnostics contract](./agent-capability-diagnostics-contracts.md). SSH and pseudo terminals remain unsupported. Unbound returns an honest result without scanning another session. Export only available names (≤128, safe invocation characters) and descriptions (≤512), ≤500 rows; omit absolute paths, Skill/config bodies and MCP metadata. Discovery is a candidate catalog, not proof of runtime activation or successful execution.
- Skill lists reuse the file completion keyboard/IME/draft/80-candidate rules and single-flight debounce. Catalogs are reused from per-composer memory for ≤30s, keyed by account/device/session/source/project/worktree and explicit retry revision; query changes filter the same catalog. Context changes isolate stale results/clicks. Missing capability, unbound, empty and failed reads show bilingual states without PTY handoff; explicit retry reloads. The existing 700 KiB host result limit also applies. The server admits only the new read operation, retains ownership/mobile scope validation, and makes no protocol-frame, database or approval changes.
- Mobile tokens are scrubbed from URL to memory and require explicit confirmation before redemption, including same-document hash navigation. Canceling an authorization screen restores the draft and replays into the remounted terminal instead of reusing its old renderer cursor. Cancellation is disabled during redemption. Native approval is never synthesized from such a token.
- Sheets ignore composing, repeated and default-prevented Escape in the bubble phase. Leaving direct input restores the coarse-pointer textarea readOnly/inputMode policy; failed optional font loading keeps a resident font and must not reject terminal setup.

### Managed Windows lifecycle and terminal recovery

- All synchronous Web device IPC work (control sockets, credentials, lifecycle waits) runs through `spawn_blocking`, not the UI thread or an async worker doing blocking I/O. Direct native conversation callers retain their blocking implementations on existing background execution paths.
- Loopback control connect uses explicit IPv4 and a 200ms deadline. Failed connects are cooled down for 3 seconds keyed by the complete discovery identity; replacement discovery bypasses old failure state. Never transparently retry a request after writing it, or cache a business error as a connect failure.
- Disconnected/unpaired desktop bridges pause fast operation/terminal polling; a non-overlapping status probe every 3 seconds detects reconnection independently of settings visibility. Cleanup ignores pending status results; slow operations must not block terminal polling.
- PID liveness alone cannot establish helper identity after reboot. Startup treats an observable non-Web-daemon executable as stale discovery, but preserves unknown/inaccessible identities and never kills an unrelated process.
- Test embedded Web networking with `src-tauri/Cargo.lock`, not only the standalone server lock. The desktop must retain mio 1.2.2 or a newer version containing atomic `WSA_FLAG_NO_HANDLE_INHERIT` socket creation; inheritable listener/client/accepted sockets leak into helpers launched after the service starts and can retain a port after successful thread shutdown.
- Managed start/stop/restart/config application is serialized. A timed-out stop retains its worker handle, reports `stopping`, and forbids another start until cleanup completes. UI status refresh must not overwrite unsaved connection configuration.
- Desktop Web server/device forms initialize from status only before editing. Background events, polling, failed actions and lifecycle results update runtime status without replacing drafts. Successful saves reconcile only the submitted draft revision; newer edits survive. Non-loopback HTTP/WS setup exposes localized risk guidance and requires explicit user opt-in, never inferred from LAN/overlay addresses: in Local Mode, one explicit LAN/VPN HTTP consent governs both the embedded listener and the auto-bridged local device profile (and unifies `autoStart`); in Remote Server Mode, listener and remote device `trustedNetwork` / `autoStart` remain independent explicit opt-ins.
- Terminal bridges split individual large frames before encoding, preserve original byte order/dimensions and ACK only after the final fragment of the original output frame has been queued. Detached/retired output queues cannot ACK newer attaches.
- `invalid_terminal_output` is a recoverable session output failure: notify the browser with terminal error status and retain the device connection. Diagnostics contain bounds/size/dimensions, never terminal contents. Authentication and other protocol rejection remain fatal. Local Web helper protocol 6 supports restricted inspection/shutdown upgrades from 1–5.

### Environment

| Key | Required | Behavior |
|---|---|---|
| `CLI_MANAGER_ADMIN_PASSWORD` | Yes | No default; Argon2 hash is stored only when creating the first user |
| `CLI_MANAGER_ADMIN_USERNAME` | No | Defaults to `admin` |
| `CLI_MANAGER_WEB_BIND` | No | Defaults to `127.0.0.1:8787` |
| `CLI_MANAGER_WEB_PORT` | No | Overrides only the port in the bind address; valid range is 1-65535 |
| `CLI_MANAGER_WEB_BIND_FILE` | No | Optional TOML file path; defaults to `<data-dir>/web-server.toml` |
| `CLI_MANAGER_WEB_DATA_DIR` | No | SQLite data directory |
| `CLI_MANAGER_WEB_DIST` | No | Defaults to `apps/web/dist` relative to the server manifest |
| `CLI_MANAGER_COOKIE_SECURE` | Conditional | Must be true for non-loopback bind unless trusted-network mode was explicitly enabled |
| `CLI_MANAGER_WEB_TRUSTED_NETWORK` | No | Explicitly allow non-loopback HTTP on a trusted network; defaults to false |
| `CLI_MANAGER_WEB_ALLOWED_ORIGIN` | No | Exact credentialed CORS and Browser WebSocket Origin |

The server also accepts `--bind host:port` and `--port number`. Precedence is command line > environment > `web-server.toml` > defaults. The final value is parsed as a `SocketAddr`; invalid or zero ports fail startup. Management result payloads are bounded before crossing the device WebSocket so oversized file previews and diffs fail with a stable error instead of disconnecting the device.

### Authentication and pairing

- Browser session Cookie is `HttpOnly`, `SameSite=Strict`, path `/`, seven-day max age; `Secure` follows configuration.
- Device tokens are random secrets; SQLite stores SHA-256 hashes only.
- Desktop-managed listeners reconcile their stored admin credentials at startup after reserving listeners. Update the existing user ID, not the account/device inventory; changed username/password atomically revokes browser sessions and unused mobile tickets. Unchanged credentials preserve their hash and sessions. Standalone environment credentials remain bootstrap-only. Failed desktop configuration application restores both the saved config and changed native password credential, and reports any rollback failure.
- Embedded desktop listeners (never standalone `apps/server`) may accept an optional `LocalAutoPair` executed inside `run_with_shutdown_ready` immediately after `configure_admin` and before `mark_all_devices_offline` in a `BEGIN IMMEDIATE` transaction. Auto-pairing is strictly idempotent per channel `clientId` (preserving Dev/Release isolation, `paired_at`, snapshots, wallpaper, history, and existing mobile sessions when `user_id` and `device_token_hash` match); `web_remote_enable_local` reuses any pre-existing keyring device token for that `clientId` (so switching Local/Remote preserves remote pairings) and deletes a keyring token on startup rollback only if it was newly minted in that call.
- Pairing codes are normalized to 6-12 ASCII letters/digits, short-lived, and single-use.
- Desktop status clears an expired pairing code in both the in-process and helper-daemon paths; the settings UI refreshes at the expiry boundary and never presents an expired code as usable.
- If token delivery to the live device queue fails, the pairing claim must be rolled back; do not leave a paired device that never received its token.

### Device connection

- Validate protocol version and hello field bounds before persisting hello data.
- New clients send stable `clientId`, shared `machineId`, and `clientKind`. They also mirror `clientId` into legacy `deviceId`, so older servers still treat Dev and installed builds as separate connections. Servers accept an older hello without the new fields by using `deviceId` as the effective client identity.
- A paired device must prove its token before `upsert_device_hello` can mark it online.
- An unpaired device may send only pairing offers and heartbeat frames.
- Replacing a device connection shuts down the older generation; only the current connection may ingest state.
- Device send queues are bounded. Queue failure closes the connection; cleanup marks the current generation offline.
- Desktop keeps delivered operations until a server `OperationAck` confirms the state update. If the local operation queue overflows, it keeps the connection alive long enough to consume ACKs, then reconnects after capacity is recovered so the server can resend deferred operations.
- Workspace publication reuses the per-device history sequence and sends bounded history summaries plus the desktop workspace snapshot (groups, projects, and Worktrees). The server stores both atomically with the accepted sequence; `/history` returns the latest summaries and workspace separately. Legacy frames without `workspace` remain valid.
- Tauri owns `/ws/device`, heartbeat, reconnect, pairing, history, and outbound queues in Rust; hiding, minimizing, or unmounting a settings component must not stop the connection.
- When `cli-manager-web-daemon` is available, it owns `/ws/device`, heartbeat, reconnect, pairing, history, and outbound queues; Tauri remains the local operation executor and keeps the existing command/event surface.
- Desktop `webDeviceApi` status queries and status-command receipts publish to the shared `webDeviceStatusSource`; settings subscribe before their initial query and reuse the global bridge's 3-second probes. Native status events invalidate the query rather than directly overwrite daemon authority. Overlapping reads coalesce, receipts from earlier requests cannot replace an accepted later snapshot, identical snapshots do not notify, and unsubscribing settings never stops the transport. Saved profiles retain the existing draft-revision guard.
- The non-secret installed profile is `.cli-manager/web-device.json`; Dev uses `.cli-manager/web-device.dev.json`. Both share `.cli-manager/machine-id`, while each profile owns a distinct stable `clientId`. `deviceToken` is keyed by `clientId` in the native credential store and must never enter a WebView payload, log, SQLite row, or JSON profile.
- Device connections outside loopback require HTTPS/WSS unless the user explicitly enables that profile's trusted-network HTTP/WS mode. Public browser HTTP origins use the same device-profile opt-in; in Remote Server Mode the managed listener and remote device keep separate trusted-network flags, while Local Mode maps the single explicit LAN/VPN HTTP consent checkbox to both.
- The embedded desktop Web service defaults to loopback and manual startup. A non-loopback bind must be a current local-interface IP or an explicit unspecified address, and must use an exact browser Origin. On desktop startup, `web_server::auto_start` runs before `web_device::auto_start` (eliminating local-mode `10061` races) and passes `LocalAutoPair` when a loopback device profile and keyring token already exist; stopping the local server via `web_remote_disable_local` disconnects `web_device` only when its saved `serverUrl` targets loopback, leaving remote server profiles untouched. In Remote Server Mode, `autoStart` remains independent from the embedded Web server's `autoStart`.
- When an Origin is still the automatically derived URL of the previous concrete listener, changing bind/port updates it to the new listener. Explicit custom domains, reverse-proxy Origins and Origins paired with unspecified binds remain authoritative.

### Browser events

- Subscribe to live broadcast before replaying SQLite events to avoid a replay/live gap.
- Persist browser events before broadcasting them.
- Replay in ascending sequence batches after `afterSequence`; ignore duplicate live sequences.
- If the client cursor exceeds the database latest sequence, replay from zero and send the lower `ready.latestSequence`.
- A lagged/slow browser receives `replay_required` and reconnects with its last successfully consumed sequence.
- Historical `history.updated` events below the initial replay high-water sequence are invalidations, not data: skip them because `ready` triggers the current HTTP snapshot. Retain the high-water event to let clients advance their cursor. Conversation/operation events remain ordered and replayable.
- Browsers coalesce invalidations into one request pair per device plus at most one delayed follow-up. Selection does not own WebSocket lifetime. `heartbeat` is emitted every 15 seconds; after ready, 45 seconds without frames triggers reconnection. Handshake/ready is bounded to 10 seconds.
- Managed shutdown explicitly cancels upgraded browser/device WebSocket handlers, including replay and first hello waits. Dropping the HTTP serve future alone is not considered socket cleanup.

### Operations

#### Read-only Web Git panel (1.4.1)

- `git.repositories`, `git.history`, `git.commit_detail`, `git.commit_diff` use `git.management`; they do not require write confirmation. Existing Git writes retain both browser intent and native confirmation.
- Browser sends registered project/worktree IDs, optional `repository` (root is empty), full commit OIDs/cursor and repository-relative paths. `git.status` / `git.diff` also accept the same optional repository. Desktop resolves nested repositories from bounded discovery, validates canonical context on every read, and never returns absolute repository paths.
- History uses the existing 50-item cursor page; detail and Diff are fetched only when selected. Rename Diff carries both path and oldPath. No automatic Fetch, mutations, SSH fallback or desktop Git Store changes.
- Browser renders a complete bounded snapshot text preview, not a second parsed/editable Diff implementation; importing the desktop Viewer would pull desktop settings/terminal-theme dependencies into the standalone Web app. Large/binary Diff is an explicit error, never silently truncated.
- Directory cache remains memory-only and bounded (96 directories/~4MiB), fresh 30s and retained 10min. Background refresh with existing data and speculative prefetch must not show a loading spinner; failures keep stale data plus explicit error. Hover/focus prefetch is idle-only, 180ms delayed, capped at six directories per mounted panel and never recursive.

```text
submitted -> waiting_device | accepted | rejected
waiting_device -> accepted | rejected
accepted -> running
running -> succeeded | failed | rejected
non-terminal -> canceled | timed_out
```

- Enabled kinds cover `conversation.*`, `project.tree.reorder`, `ssh.*`, `file.*` (including `file.read_text` and `file.read_image`), `git.*` (including `git.diff`), `worktree.*`, and `hook.*`; the selected device must advertise the matching capability.
- Offline devices reject new operations with `device_offline`; the browser must keep the draft local.
- Same `(user,idempotencyKey)` with different device, kind, or payload returns `idempotency_conflict`.
- An exact idempotency hit is returned before re-checking the device's current capability or online state.
- Only device frames update accepted/running/terminal states. Browser/UI code must never infer success.
- Browser conversation payloads carry `source`, the opaque registered `projectId`, optional `worktreeId`, and `prompt`; `conversation.prompt` additionally carries `sessionId`. They never carry a local path or project key.
- The project tree is the browser's single authoritative project/Worktree selector. The desktop header only displays that context; project/Worktree quick-start synchronizes it before later conversation or management requests.
- Before launch, desktop matches the registered project/Worktree, CLI source and canonical path boundary. `conversation.prompt` additionally matches desktop history and rejects sessions owned by a live terminal. Rust owns the child process, structured handshake, approval and completion; Hook installation and renderer visibility are not prerequisites. SSH conversations remain rejected.
- `conversation.history` resolves a locally indexed session and sends only user/assistant text after source/session/cwd validation. It does not launch a CLI or upload tool arguments. History is uploaded only when selected, not in background workspace snapshots.
- Device `conversation_event` frames carry operation/session/project/source IDs, a per-operation sequence starting at 1, kind, optional message ID/text and timestamp. Storage commits the event and `conversation.updated` replay item atomically before an exact-sequence `conversation_ack`. Device outboxes retain message and operation frames until ACK, and replay unacknowledged frames after reconnect.
- GET `/api/conversations?deviceId=...` lists synchronized conversations; GET `/api/conversations/{sessionId}?deviceId=...` returns persisted events. Queries validate the current account, device owner and optional mobile device scope. Message storage has no automatic expiry, matching browser replay retention; deleting the service database removes this cache.
- `/api/mobile/tickets` creates single-use short-lived tokens for logged-in accounts. `/api/mobile/redeem` exchanges a token for an HttpOnly browser Cookie limited to one device. `/api/mobile/sessions` lists authorizations and DELETE `/api/mobile/sessions/{id}` revokes them and signals open sockets to close. Mobile sessions cannot mint tickets, bind devices or access another device.
- Desktop `/api/mobile/device-ticket` and `/api/mobile/device-ticket/revoke` require the current device Bearer credential and matching deviceId; credentials remain in native storage. QR URLs contain only short-lived tokens in the fragment. Both desktop `WebMobileAccess` and browser `MobileQr` (`apps/web/src/BrowserAccess.tsx`) allow mobile QR generation on non-loopback HTTPS origins or non-loopback HTTP origins when `trustedNetwork` is explicitly enabled (with `AuthStatusResponse.trustedNetwork` exposed only after authentication, defaulting `false` on older servers); loopback origins always block mobile QR. Local daemon protocol 2 prevents reuse of pre-conversation helpers, and upgrades only helpers with no pending operation.
- Pure validation failure or a desktop user denial may transition directly from `submitted/waiting_device` to `rejected`; no side effect may start first.
- `payload.confirmed=true` records browser intent only. Dangerous management writes, Git Fetch, and SSH new-host-key acceptance must also receive a native desktop confirmation that cannot be forged by the remote browser. `project.tree.reorder` is the only confirmation-free metadata write: desktop validates the complete sibling ID set and group ancestry before persisting it.
- `project.tree.reorder` carries `itemType`, `itemId`, nullable `targetParentId`, and the complete `orderedIds` for that level. Desktop is authoritative, rejects stale/missing/duplicate/colliding IDs and group cycles, then reuses the existing project Store move/reorder actions. Worktrees are never draggable.
- Web project-tree context menus use two management kinds:
  - `project.start`: `{targetType, targetId?, targetIds?, launchMode, direction?}` where `targetType` is `project|worktree|group|selection`, `launchMode` is `internal|external|split`, and `direction` is `horizontal|vertical` for split launch only. A single project/worktree/group quick-start button defaults to `internal`.
  - `project.action`: `{action, targetType, targetId, confirmed?}`. The action prefix must match `targetType`; supported actions are the project/group/Worktree actions exposed by the desktop Sidebar, including directory/files/history/provider, rename/edit, clone, group creation/add/batch/focus/stop, Worktree dependency install/finish/discard, and delete actions.
- `project.start` returns `{launched, sessionIds?, launchMode, direction?}`. `external` returns no session IDs; `split` accepts exactly one target. The desktop resolves every ID from its current Store, applies Worktree provider overrides, and only then creates an internal terminal or opens an external Windows Terminal.
- Management operations execute serially in the desktop bridge. Files/Git/Worktree paths are resolved from registered desktop project/Worktree state, not from history presence or a browser-provided root.
- The Web client sends IDs and display intent only; it may render the read-only cwd supplied by the authenticated workspace response, but never sends that cwd back as operation authority. Environment variables, startup commands, provider credentials, and native confirmation state never cross from the browser. File and Git paths are relative to the selected registered context. `project.action` is dispatched through the desktop Web action bus so existing Sidebar handlers remain the behavior authority.
- Operation results use Web-specific DTOs: never return SSH credentials, identity/proxy paths, raw OpenSSH stderr, local Worktree paths, Hook config paths, or database paths.
- Hook `status/test` always use `autoRepair=false`; Web cannot choose Hook directories.

## 4. Validation & Error Matrix

| Condition | Result |
|---|---|
| Missing/expired browser Cookie | HTTP 401 or Browser WS close 4401 |
| Browser WS Origin missing/mismatched | HTTP 403 `origin_required` / `origin_forbidden` |
| Wrong device protocol/token/first frame | WS policy/auth close |
| Device sequence exceeds `i64` or repeats | Reject overflow; duplicate snapshot is acknowledged without rewriting |
| Invalid/expired/used pairing code | `invalid_pairing_code`, `pairing_code_expired`, `pairing_code_used` |
| Pairing device disconnects before token queueing | Roll back claim; `device_disconnected` |
| Unknown user device | `device_not_found` |
| Offline user device | `device_offline` |
| Unsupported operation or blank prompt | `unsupported_operation_kind` / `invalid_operation_payload` |
| Invalid project launch target/mode, missing ID, empty selection, or invalid split direction | `invalid_operation_payload` |
| Project/group/Worktree ID is stale or Worktree is missing | `project_not_found` / `group_not_found` / `worktree_not_found` / `worktree_missing` |
| Split launch contains more than one target | `invalid_operation_payload`; no session is created |
| External launch targets an SSH project | `ssh_project_unsupported`; no terminal is opened |
| Project action prefix does not match target type or action is not allowlisted | `invalid_operation_payload` / `unsupported_operation_action` |
| Stale/invalid project tree order or group cycle | `project_tree_conflict` / `invalid_operation_payload`; no partial reorder |
| Missing browser intent flag for a managed write | `operation_confirmation_required` before dispatch |
| Desktop user rejects a managed write | Terminal `rejected` with no local side effect |
| Local operation queue reaches its bound | Defer excess requests, consume ACKs, reconnect after capacity recovers |
| History tuple or resume session does not match desktop history | `history_context_not_found` / `invalid_session_id` |
| CLI exits before emitting `session_started` | Fail only the operation; do not publish a conversation event under the temporary operation ID and do not list it as a resumable session |
| A legacy conversation contains only failure events and no `session_started` | Exclude it from `/api/conversations`; clear a browser-selected session when it is absent from the refreshed resumable set |
| A valid resume session is absent from the desktop UI's current history page | Query by session ID, source, and canonical project cwd; force-refresh the history catalog once before returning `history_context_not_found` |
| Missing project/Worktree, source mismatch, or SSH target | Structured desktop rejection without launching a command; Hook availability does not gate structured conversations |
| Project startup arguments contain a terminal `resume` selector | Strip the terminal selector; use only the validated operation `sessionId` for `thread/start` or `thread/resume` |
| Managed server restarts while browser/device WebSockets are active | Bound graceful shutdown, close remaining connections, release the old SQLite pool, join the old server thread, then bind the replacement |
| Conversation event races with an operation-status writer | Reserve the SQLite writer with `BEGIN IMMEDIATE`; do not upgrade a stale deferred read transaction |
| Canonical `cwd` escapes the registered native/WSL root | Reject before operation execution |
| Remote plaintext device URL | Reject profile/start; only loopback may use `ws://` |
| Invalid state jump | `invalid_operation_transition` |
| Workspace snapshot exceeds item/string bounds or contains an unknown source/environment/status | Reject the whole frame as `invalid_history_snapshot`; do not advance the history sequence |
| Applied migration checksum differs only by LF/CRLF | Rewrite to the embedded migration checksum, then run normal SQLx validation |
| Applied migration checksum differs by SQL content | Preserve SQLx `VersionMismatch`; never auto-repair |
| Unknown `/api/*` path | JSON 404; never SPA `index.html` |
| Tap session deep link is not in authenticated inventory | Do not attach it; show the normal workspace selection |
| Missing transcript project/session IDs, control characters, or fractional/negative/oversized cursor | `invalid_operation_payload` before dispatch |
| Transcript PTY belongs to another project/Worktree, is SSH/handoff/non-PTY, or was removed during I/O | `history_context_not_found`; no text returned |
| No exact CLI binding, missing/mismatched history, or unsupported CLI | `available=false` with `unbound`, `missing` or `unsupported`; do not guess |
| CLI binding or project root changed during history I/O | Revalidate and withhold the old content |
| Missing `/tap/assets/*` file | HTTP 404; never Classic or Tap index |
| Tap switches device while an old HTTP 401 body is pending | Ignore the disposed flight; keep the new authenticated scope |
| Tap project start finishes while close confirmation is open | Close only the originally displayed terminal if confirmed |
| Tap cancels mobile authorization or retries one renderer | Restore/replay the affected mount without resending input or unmounting cached siblings |

## 5. Good / Base / Bad Cases

- Good: browser reconnects with sequence 42, receives persisted events 43..N, then live events without gaps or duplicates.
- Good: online operation stays submitted until desktop accepted/running/final frames arrive.
- Good: a desktop project with no history session still appears in the Web tree because project navigation comes from `workspace.projects`, not from `history_sessions`.
- Good: a CLI process that exits during initialize fails its operation without creating a resumable conversation; an old failure-only row is invisible after upgrade.
- Good: restoring a valid session older than the first desktop history page succeeds after an exact catalog lookup and one forced refresh, while source and canonical cwd are still verified.
- Good: Classic Web project navigation never renders session rows; dragging a project or group writes through the desktop Store and the next workspace snapshot confirms the final order. Optional Tap instead groups live PTY sessions beneath registered projects without changing native ordering.
- Good: right-click quick-start sends only a project/group/Worktree ID, and the desktop returns the created session IDs after resolving the current native project state.
- Good: a dangerous context-menu action carries browser intent plus native confirmation; denial produces a terminal rejection without deleting or stopping anything.
- Good: desktop groups and Worktrees preserve their IDs and hierarchy while only safe display/launch context fields cross the device boundary.
- Good: installed and Dev clients run concurrently on one machine with different `clientId` values and the same `machineId`; reconnecting either client does not replace the other connection or workspace snapshot.
- Base: dispatch races with a disconnect; operation becomes `waiting_device` and is resent after device reconnect.
- Base: service restarts; cached history remains readable, all devices start offline, and no Redis state is required.
- Base: an older desktop sends `HistorySnapshot` without `workspace`; the server accepts it and the Web client may fall back to legacy history-derived contexts.
- Base: a Windows checkout changes an applied migration from LF to CRLF; startup repairs only that byte-level line-ending drift and continues.
- Base: the window is hidden while the Rust worker remains connected; queued operations are delivered when the WebView bridge is ready.
- Base: the renderer reloads after an operation reached accepted/running; the bridge checks native conversation ownership and does not execute a live turn again. An interrupted non-running operation is reported instead of blindly replayed.
- Base: 129+ operations arrive; the first queue remains bounded, ACKs still drain, and deferred operations are recovered on reconnect.
- Bad: mark a paired device online before validating its token.
- Bad: return pairing success after DB claim if the device token could not enter the live queue.
- Bad: trust browser `cwd/sessionId`, build a resume command before validation, or store `deviceToken` in frontend state.
- Bad: allow `submitted -> succeeded`, trust browser-provided success, or serve SPA HTML for an unknown API route.
- Bad: treat `payload.confirmed` as authorization, expose native paths/SSH stderr in results, or remove a local operation before its server ACK.
- Bad: overwrite `_sqlx_migrations.checksum` for an unknown mismatch or rerun an already-applied migration.
- Bad: derive the Web project tree from history rows, or upload full desktop `Project` records containing `env_vars`, startup commands, credential references, or provider overrides.
- Bad: let the browser send `cwd`, shell text, environment variables, or a direct delete command; the desktop must resolve the target ID and reuse the native Sidebar action handler.
- Bad: accept a browser-provided partial sibling list, persist Web-only ordering, allow Worktree dragging, or move a group into itself/its descendants.
- Good: Tap reads an exact bound Claude/Codex transcript, keeps input on the same PTY, and exposes native permission menus through terminal keys.
- Base: old devices lack `terminal.transcript`, or a new CLI has no binding yet; Tap explicitly reports unavailable chat and keeps terminal usable.
- Bad: use a recent-by-cwd conversation as a terminal's chat, expose tool/internal log fields, or export a stale binding after asynchronous I/O.

## 6. Tests Required

- `cargo fmt --manifest-path apps/server/Cargo.toml --check`.
- `cargo check --manifest-path apps/server/Cargo.toml`.
- `cargo test --manifest-path apps/server/Cargo.toml` with assertions for:
  - Argon2 and Cookie flags.
  - pairing normalization.
  - strict operation transitions.
  - full history snapshot replacement.
  - newer device connection generation replacing the old one.
  - health, protected route, and JSON API fallback routing.
  - known LF/CRLF migration checksum drift is repaired while unknown drift remains `VersionMismatch`.
  - active-connection shutdown releases the listener/database, and conversation events wait for a concurrent writer without `SQLITE_BUSY_SNAPSHOT`.
- `cargo test --manifest-path crates/web-protocol/Cargo.toml` to lock camelCase fields, snake_case statuses, and dotted browser event names.
- Protocol tests must assert that legacy history frames omit `workspace`, current frames serialize `workspace.updatedAt/groupId` in camelCase, and no sensitive desktop project fields exist in the DTO.
- Server storage tests must assert that an accepted snapshot persists the workspace atomically and that a newer snapshot replaces it without changing history pagination semantics.
- `npm run web:typecheck` and `npm run web:build`.
- `cargo fmt --manifest-path src-tauri/Cargo.toml --check`, `cargo check --manifest-path src-tauri/Cargo.toml`, and `cargo test --manifest-path src-tauri/Cargo.toml web_device` with assertions for URL TLS policy, profile/token serialization, queue bounds/deduplication, profile replacement, and native path boundary rejection.
- `npx tsc --noEmit` and `npm run build` for the desktop bridge and settings integration.
- Contract review: Rust camelCase/snake_case payloads must match `src/shared/types/webBrowser.ts`, the shared browser transports and Classic compatibility entries.
- Management contract review: server enabled kinds, desktop `MANAGEMENT_KINDS`, Web controls, capabilities, and confirmation sets must match exactly.
- Project-tree contract tests must assert that `project.start` accepts ID-only project/group/Worktree/selection payloads, rejects SSH external launch and multi-target split launch, and returns session IDs only for internal/split launches.
- Project-action contract tests must assert target/action prefix matching, allowlist rejection, native confirmation for destructive actions, and reuse of the desktop Sidebar behavior through the action bus.
- Tap: `npm run tap:typecheck`, `npm run tap:test`; shared renderer queue and host transcript unit/integration tests; `apps/server/tests/tap_static.rs` for both SPA roots, deep links, static asset and JSON API isolation.
- Transcript tests assert canonical text-only export, pagination/Unicode-safe truncation, exact source/CLI/cwd/context, missing binding and rejection after PTY/root changes during I/O. Server tests assert required IDs/cursor bounds/capability and forbidden cwd/root payload fields.
- `apps/web-tap/src/terminalWrites.test.mjs` asserts one start per frame, three-batch visible priority, hidden/timer/wake progress and cancellation.
- Browser fixture in `.trellis/tasks/10-16-optional-tap-web/browser-check.mjs` covers IME, draft/selection restore, interrupted paste without retry, desktop grid ownership, 5001-frame batching, two-renderer scheduling, renderer retry with sibling identity retained, phone reading/direct input, optional-font failure, frozen close target, late 401/stale callbacks across devices, Escape ownership and explicit token redemption/cancellation. Synthetic viewport tests cannot replace real iOS/Android keyboard acceptance.

## 7. Wrong vs Correct

```typescript
// Wrong: matching cwd does not prove a live PTY owns this conversation.
const detail = recentSessions.find((item) => item.cwd === project.path);
// Correct: use host-owned CLI identity and revalidate the PTY/root after I/O.
const boundId = terminal.cliSessionId;
const detail = await readExactHistory(boundId, source);
await revalidateTerminalContext(projectId, worktreeId, terminal.id, boundId);
```

### Wrong

```rust
// Marks a paired device online before token verification and allows a direct terminal jump.
storage.upsert_device_hello(...).await?;
storage.update_operation_status(device_id, id, OperationStatus::Succeeded, ...).await?;
```

```typescript
// Wrong: browser-provided context is used directly in a shell command.
const command = `codex resume ${payload.sessionId}`;
createSession(undefined, payload.cwd, command);
```

```typescript
// Wrong: history rows are treated as the authoritative project catalog.
const projects = unique(history.map((session) => session.projectKey));
```

### Correct

```rust
// Correct: repair only an exact alternate-line-ending checksum, then let SQLx validate normally.
repair_migration_line_endings(&pool).await?;
sqlx::migrate!("./migrations").run(&pool).await?;
```

```rust
let owner = storage.device_user_id(device_id).await?;
if owner.is_some() && !storage.verify_device_token(device_id, token_hash).await? {
    return Err(auth_error);
}
storage.upsert_device_hello(...).await?;
// Success is accepted only after the persisted state reached Running.
storage.update_operation_status(device_id, id, OperationStatus::Succeeded, ...).await?;
```

```typescript
// Correct: resolve the registered ID locally, validate the canonical root,
// then delegate conversation execution to the native structured runtime (no Hook gate).
const { project, cwd } = resolveRegisteredContext(payload.projectId, payload.worktreeId);
await webDeviceApi.validateContext(project.path, cwd);
// Browser intent is not sufficient for writes; obtain native desktop approval first.
await webDeviceApi.accepted(operation.id);
await webDeviceApi.running(operation.id);
```

```typescript
// Correct: the desktop publishes a bounded workspace DTO; cwd is display-only
// and returned only after browser authentication and device ownership checks.
await webDeviceApi.publishWorkspace(workspace, sessions);
/* workspace = {
  groups,
  projects: projects.map(({ id, name, groupId, source, environmentType }) =>
    ({ id, name, groupId, source, environmentType, cwd })),
  worktrees: worktrees.map(({ id, projectId, name, branch, status }) =>
    ({ id, projectId, name, branch, status, cwd })),
  updatedAt: Date.now(),
}; */
```

```typescript
// Correct: the browser sends an ID and launch intent; desktop state supplies cwd and startup details.
await submit("project.start", {
  targetType: "worktree",
  targetId: worktreeId,
  launchMode: "internal",
});
```
## 真实终端通道

- attach 允许可选 `afterSequence`（PTY sequence，不是 browser event sequence）；旧客户端省略时仍请求完整回放。当前性能实现使用 xterm 写入完成后的游标；分片边界和与在途输出重叠的恢复语义尚待完整验收，不视为端到端 ACK 背压。
- 浏览器实时输出通过独立订阅流接入 xterm，避免更新页面级 React state；同尺寸数据批量写入。性能测试中的突发批处理结果不能替代持续网络及后台场景验证。

- 浏览器只通过已认证的 `/ws/browser` 发送 `terminal_command`；服务端必须同时校验登录用户、移动浏览器 `device_scope`、设备归属、Session ID、输入大小和 resize 范围，再转发到目标设备连接。
- 设备通过 `terminal_output` 和 `terminal_status` 发布实时帧。服务端只向设备所属用户的浏览器广播，不写入 `browser_events` 或 SQLite；断线恢复由浏览器重新 attach，并复用桌面 PTY daemon 的回放能力。
- 浏览器不得获得桌面 PTY daemon 地址或 token。桌面 React bridge 是 Web 设备通道与本地 PTY 之间的唯一适配层；Web 必须使用独立的 `PtyHostSocket` 客户端，禁止在桌面显示连接上重复 attach。
- 项目启动操作仍以桌面登记的项目/Worktree ID 为权威。`project.start` 成功结果中的 `sessionIds[0]` 是浏览器 attach 的 PTY ID；历史 CLI Session ID 不得当作 PTY ID 使用。
- 桌面端终端命令队列最多保留 256 项，溢出时淘汰最早命令；PTY 输出按约 16ms 合并转发并携带 reset/replay 与真实 cols/rows。桌面有输出消费者时由桌面独占 resize，Web 只按 PTY 尺寸镜像；桌面无消费者时 Web 可 resize。detach 只释放 Web observer 连接，不关闭 PTY。
- 设备协议版本为 3，本地 Web daemon 请求协议版本为 5；旧 1–4 版仅允许使用其发现协议版本执行状态检查与退出，空闲后升级，不混用业务帧。设备连接停止必须取消当前 TCP/握手，旧代次不能写回新连接状态。

## 内嵌服务启动就绪

- 服务必须先成功绑定监听端口，再打开 Web SQLite、更新管理员凭据、执行可选的本机自动配对（`LocalAutoPair`）并将设备标记离线。端口被占用时不得产生这些存储副作用；本机模式自启须确保服务先就绪再触发本地设备连接，启动失败须回滚配置、凭据及当次新铸造的设备令牌。
- 桌面 `WebServerManager` 的 `running=true` 只能在监听、存储初始化和路由构建全部成功后设置；启动命令等待显式 ready 结果，失败或 20 秒未就绪时回收托管线程并返回错误。
- 内嵌服务可绑定回环地址、当前机器实际拥有的网卡 IP，或显式的 IPv4/IPv6 unspecified 地址；具体非回环地址默认生成对应 HTTP Origin 并记录 `preferredInterface`（DHCP 切换导致已保存网卡 IP 消失时，通过 `bindIpMissing` / `suggestedRebindIp` 暴露一键重绑建议），unspecified 地址必须配置精确 Origin。
- 非回环监听必须向设置页暴露风险状态。HTTPS Origin 使用 Secure Cookie；HTTP 只适用于受信局域网或加密虚拟组网。运行中应用新配置失败时必须恢复旧配置并重新启动旧监听。
