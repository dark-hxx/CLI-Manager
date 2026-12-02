# Design: Tap Workbench UI Overhaul & Terminal Size Ownership

## Root-Cause Statement
`useXTermController` currently defines desktop viewport visibility solely via `isVisible && document.visibilityState !== "hidden"`, which stays `true` on Windows whenever CLI-Manager is unfocused or covered by a browser window; consequently `useWebDeviceBridge` keeps `controlMode === "desktop"` permanently locked and rejects Web terminal resize requests. Fixing this at the desktop viewport ownership boundary (`terminalSizeOwnership.ts` + `useXTermController.ts` + `useWebDeviceBridge.ts`) while extending `TerminalCommand::Resize` with an optional `claim` field provides clean focus-based handoff plus explicit user override without touching the symptom layer.

## Scenario Matrix Coverage (§5)
| Dimension | Handling |
|---|---|
| Window focus (desktop focused vs blurred/covered) | Focused + visible desktop window owns PTY (`"desktop"`). When desktop loses focus (`blur`), after 250ms debounce `syncTerminalControlModes(false)` hands active bridge ownership to `"web"` so Web desktop browsers auto-fit; regaining desktop `window focus` immediately runs `syncTerminalControlModes(true)`, clearing manual `"web"` overrides and reclaiming desktop PTY size. |
| Split pane | Only active/visible split panes with `document.hasFocus()` report `hasFocusedDesktopViewport === true`. Hidden panes never claim size. |
| Minimized / tray | `document.visibilityState === "hidden"` makes both `visible()` and `focused()` false, releasing PTY size to Web cleanly. |
| UI presentation mode (sidebar expanded / collapsed / phone drawer) | Desktop supports `sidebarOpen` toggle via `Preferences` (`true` default); collapsed state collapses CSS grid to 1 column (or 2 with docked inspector) and surfaces a reopen button in `SessionHeader`. Phone continues using edge-swipe left/right drawers. |
| Multi-session / Workspan | Each `WebTerminalBridge` tracks its own `sizeOwnerOverride` (`"web" \| "desktop" \| null`). Switching tabs on Web runs `fit()` only on the active visible `Terminal`; hidden mounted sessions never send `resize`. |
| Phone vs Desktop browser | Phone/coarse browsers default `terminalSize` preference to `"desktop"` (preserving text-reflow reading mode without squeezing desktop PTY to 45 cols), while still honoring an explicit user toggle to `"web"` if desired. Desktop browsers default to `"auto"` (automatically fitting browser when desktop is unfocused). |
| Conversation vs Terminal view | When `view === "chat"`, `Terminal` has `visible === false` and must never emit `resize` frames. |
| Reconnect / offline / legacy server | `claim` on `TerminalCommand::Resize` uses `#[serde(default, skip_serializing_if = "Option::is_none")]`, ensuring Classic Web (`apps/web`) and older messages deserialize identically. |

## Discovery List (Code Touchpoints)
- **Protocol & Server**:
  - `crates/web-protocol/src/lib.rs` — Add optional `claim: Option<String>` to `TerminalCommand::Resize` + serde tests.
  - `apps/server/src/ws.rs` — Validate `claim` (`None | Some("web") | Some("desktop")`) in `valid_terminal_command` + tests.
  - `src/shared/types/webBrowser.ts` — Add `claim?: "web" | "desktop"` to `BrowserTerminalCommand`.
  - `src/shared/lib/webDevice.ts` — Add `claim?: "web" | "desktop"` to `WebTerminalCommand`.
- **Desktop Size Ownership & Bridge**:
  - `src/shared/lib/terminalSizeOwnership.ts` — Add `focused?: () => boolean`, `hasFocusedDesktopViewport`, and `subscribeDesktopOwnershipChanges` / `notifyDesktopOwnershipChange`.
  - `src/shared/lib/terminalSizeOwnership.test.mjs` — Unit tests for focus ownership and change listeners.
  - `src/features/terminal/hooks/useXTermController.ts` — Wire `document.hasFocus()`, `focus` / `blur` / `visibilitychange` listeners into `registerDesktopViewport` and `notifyDesktopOwnershipChange`.
  - `src/features/terminal/hooks/useWebDeviceBridge.ts` — Track `sizeOwnerOverride`, implement `resolveTerminalControlMode`, `syncTerminalControlModes(clearOverridesOnFocus)`, `claim` handling in `resize`, and debounced focus/blur subscription.
  - Confirmed unrelated: `src-tauri/src/commands/web_device.rs`, `src-tauri/src/web_daemon.rs`, `src-tauri/src/web_device_outbox.rs` (only forward `TerminalCommand` via `crates/web-protocol` without matching on `Resize` variants; checked via `git grep`).
  - Confirmed unrelated: `apps/web/src/WebTerminal.tsx` (Classic Web stays unaffected; `claim` is optional).
- **Tap Web (`apps/web-tap/src/`)**:
  - `useWorkspace.ts` — Forward optional `claim` in `resize`.
  - `preferences.ts` — Persist `sidebarOpen`, `terminalSize`, `terminalComposerOpen`.
  - `i18n.ts` — Synchronized `zh` and `en` keys.
  - `Terminal.tsx` — `webOwned` resolution, `toggleSizeOwner` (`claim: "web" | "desktop"`), top-right size pill, `.is-mirrored` state.
  - `projectTree.ts` — CLI vs path disambiguation (`disambiguator`), `collectActiveSessions` helper, single same-name session collapse metadata.
  - `Sidebar.tsx` — Pinned Active sessions section, deduplicated projects with CLI badges, direct single-session attach, desktop collapse trigger, full-width device button in footer.
  - `SessionHeader.tsx` — Sidebar reopen button, deduplicated identity header (status + title + CLI badge + worktree badge), clean desktop top actions.
  - `SessionView.tsx` & `Dock.tsx` — Desktop terminal compact bar (`terminalComposerOpen`) + deduplicated `DockStatus`.
  - `Settings.tsx` — `terminalSize` segmented setting in Display.
  - `App.tsx` — Wire desktop `sidebarOpen` grid layout and `onToggleSidebar`.
  - `styles.css`, `session.css`, `panels.css`, `chat.css`, `turnRail.css` — Visual polish, mirror stage styling, compact terminal dock, aligned chat floating controls & table styling.
  - `projectTree.test.mjs`, `nativeCommand.test.mjs` — Updated & extended tests.
- **Docs**:
  - `CHANGELOG.md`, `docs/功能清单.md`, `apps/web-tap/DESIGN.md`, `apps/web-tap/README.md`.
