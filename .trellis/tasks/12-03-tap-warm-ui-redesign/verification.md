# Verification: Tap Workbench Warm Obsidian UI & Interaction Redesign

## Automated Checks (post light-brightening + AgentMascot + docs edits)

- `npm --prefix apps/web-tap test`: 183/183 passed (0 failed, 0 skipped, 0 cancelled)
- `npm --prefix apps/web-tap run typecheck`: passed (`tsc --noEmit`, exit 0)
- `npm --prefix apps/web-tap run build`: passed (`tsc --noEmit && vite build` -> `apps/web/dist/tap`, exit 0)
- `npm run check:architecture -- --strict`: passed (1607 source files, 0 above 2000 lines, 0 new violations)
- `node .gitnexus/run.cjs detect-changes --scope all --repo .`: clean run without `partial` or `truncated` flags
- Rust backend (baseline follow-up #40): `cargo test --lib live_transcript` (14 passed, 0 failed), `cargo test --lib hook_client` (13 passed, 0 failed), `cargo check` exited 0 (no Rust files modified in light/mascot pass)

## Static & Policy Audits (`apps/web-tap/`)

- **Cool violet / legacy dark cleanup**: 0 matches for `280`, `283`, `285`, `#a78bfa`, `#c4b5fd`, `#1c1b22`, `#0e0e13` across `apps/web-tap/src/` and `apps/web-tap/index.html`.
- **Theme parity (`styles.css`, `panels.css`, `chat.css`, `preferences.ts`, `index.html`)**: `:root` light mode brightened (`--bg: #ffffff`, `--surface: #fbfaf8`, `--surface-elevated: #ffffff`, `--muted: #f4f2ef`, `--border: #ece9e4`, `--bubble: #fff6f2`, `--warning-surface: #fffbeb`, `.is-current: #f1efec`, `theme-color: #ffffff`); `:root[data-theme="dark"]` kept unchanged (`--bg: #121110`, `--surface: #191816`, `--surface-elevated: #22201d`, `theme-color: #121110`).
- **i18n parity (`apps/web-tap/src/i18n.ts`)**: 336 `zh` / 336 `en` keys, 0 missing, 0 empty, 0 placeholder mismatches (including Phase 1's 12 keys, follow-up's 16 keys, and mascot pass's 2 keys: `showMascot`, `showMascotHint`).
- **Scope isolation**: 0 `apps/web` UI or state imports inside `apps/web-tap`.
- **Real-data policy**: `DockStatus` / `TerminalCompactBar` render only real host/Git data (0 fabricated quota or usage percentages); `TaskDrawer` / `TerminalTaskPill` derive strictly from transcript `TodoWrite` / `update_plan` steps via `latestSessionTodos`.
- **Default-collapsed process groups**: `TurnView` maintains `expanded === false` initially (verified in unit tests and live Playwright DOM).

## Visual Verification (verifier Phase B #20, follow-up #39, and bright-light + mascot #50, headless Edge on built `apps/web/dist/tap`)

- Desktop (`1280×860`, dark & light) and mobile (`390×844`, dark & light): 0 page errors, 0 horizontal overflow.
- Phase 1 (#20) verified warm obsidian dark & paper light computed colors, `rgb(21, 20, 18)` (`#151412`) xterm viewport, `.tap-model-pill` (`line-height: 1.35`) descender clearance, and non-overlapping mobile `.tap-terminal-chips` above row 1.
- Follow-up (#39) verified calm neutral dark/light sidebar with 2px terracotta left indicator bar and neutral badges, borderless DSH execution process (`border-top-width: 0px`, collapsed by default, flat icon-aligned rows + action summary when expanded), `<task-notification>` rendered as `Agent finished` step inside `.tap-process` (1 user bubble total), zero XML bubbles for `/model`, and Settings `uiFont` (`System`/`Sans`/`Serif`/`Mono`) + `monoFont` (`System`/`Tap Mono`/`Cascadia`/`JetBrains`/`Fira`) switching `data-ui-font`/`data-mono-font` and persisting to `localStorage`.
- Bright-light & mascot (#50) verified `#ffffff` canvas, `#fbfaf8` sidebar with `#f1efec` active row, `#fff6f2` user prompt bubble, Claude terracotta pixel crab perched cleanly on `.tap-composer` without overlapping `.tap-jump` or messages (click boop preserves textarea focus), working Codex periwinkle pixel cat perched on `TaskDrawer` with `.tap-composer-mascot` suppressed on handoff, and clean `390×844` mobile layout.
- Screenshots captured under verifier artifact directory:
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-light-bright-mascot.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-dark-codex-mascot.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\mobile-light-bright-mascot.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-dark-chat.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-light-chat.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-dark-terminal.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\mobile-dark-chat.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\mobile-light-terminal.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\mobile-light-alert.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-light-dsh-collapsed.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-dark-dsh-expanded.png`
  - `C:\Users\1\.gemini\antigravity\brain\e3eb7817-4e86-4007-8966-51e2800c7ca0\desktop-dark-settings-fonts.png`
