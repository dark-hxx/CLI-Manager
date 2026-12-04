# Verification: Tap Workbench UI Overhaul & Terminal Size Ownership

## Automated Verification Commands & Observed Results

| Check | Command | Result |
|---|---|---|
| Protocol unit tests | `cargo test --manifest-path crates/web-protocol/Cargo.toml` | Passed: 8 passed, 0 failed |
| Web server unit & integration tests | `cargo test --manifest-path apps/server/Cargo.toml` | Passed: 61 unit + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static` passed, 0 failed |
| Tauri Rust check | `cd src-tauri; cargo check` | Passed (exit code 0) |
| Root TypeScript check | `npx tsc --noEmit` | Passed (exit code 0) |
| Shared ownership & bridge polling tests | `node --test src/shared/lib/terminalSizeOwnership.test.mjs src/shared/lib/webBridgePolling.test.mjs` | Passed: 13 passed, 0 failed (4 ownership + 9 bridge polling) |
| Tap Web TypeScript check | `npm run tap:typecheck` | Passed (exit code 0) |
| Tap Web test suite | `npm run tap:test` | Passed: 134 passed, 0 failed |
| Classic Web TypeScript check | `npm run web:typecheck` | Passed (exit code 0) |
| Combined Web + Tap production build | `npm run web:build` | Passed (`apps/web/dist` and `apps/web/dist/tap` built cleanly) |
| Architecture line/layer check | `npm run check:architecture -- --strict` | Passed: 1583 source files; 0 above 2000 lines; 0 new violations |
| GitNexus change analysis | `node .gitnexus/run.cjs detect-changes --scope all --repo .` | Checked: 36 files, 29 symbols, 7 execution flows on `useXTermController` (scoped exclusively to `registerDesktopViewport` focus/blur listeners) |

## Manual / Real-Environment Follow-ups
- Live Windows/WSL PTY + desktop browser + mobile browser visual & interaction walkthrough against a running `cli-manager` desktop instance (`npm run tauri dev` + `/tap/`), verifying:
  - Alt-Tab between CLI-Manager and browser auto-hands off PTY width after 250ms debounce and restores desktop width on refocus.
  - Manual toggle `适应网页` / `跟随桌面` (`Fit browser` / `Follow desktop`) in top-right pill, dock bar, and Settings.
  - Bilingual (`zh-CN` / `en-US`) and Light/Dark theme switching across sidebar, header, compact terminal bar, and conversation tables.

## Follow-up Integration Verification (Claude v2.1 Dedup, `terminal.read_attachment` & Tap AGY Conversation/Attachments)

| Check | Command | Result |
|---|---|---|
| Web server unit & integration tests | `cargo test --manifest-path apps/server/Cargo.toml` | Passed: 76 passed (62 unit + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static`), 0 failed |
| Tauri Rust check | `cd src-tauri; cargo check` | Passed (exit code 0) |
| History `parse_message` dedup tests | `cd src-tauri; cargo test --lib parse_message` | Passed: 9 passed, 0 failed |
| History `live_transcript` tests | `cd src-tauri; cargo test --lib live_transcript` | Passed: 12 passed, 0 failed |
| History command library tests | `cd src-tauri; cargo test --lib commands::history` | Passed: 317 passed, 0 failed, 1 pre-existing ignored (`index_memory_probe`) |
| Attachment read security tests | `cd src-tauri; cargo test --lib file_read_attachment` | Passed: 2 passed, 0 failed |
| Filesystem command library tests | `cd src-tauri; cargo test --lib commands::fs` | Passed: 59 passed, 0 failed |
| Web device capability tests | `cd src-tauri; cargo test --lib web_device` | Passed: 20 passed, 0 failed |
| Web daemon capability tests | `cd src-tauri; cargo test --lib web_daemon` | Passed: 18 passed, 0 failed |
| Note on `src-tauri` integration binary target | `cargo test` (without `--lib`) | Hits pre-existing compile error in unowned `src-tauri/tests/web_listener.rs:74` (`Config` missing `local_auto_pair` and `sync_admin_credentials`) |
| Bridge menu & transcript integration tests | `node --test src/features/terminal/lib/webManagement.menu.test.mjs src/features/terminal/lib/webTerminalTranscript.integration.test.mjs` | Passed: 8 passed, 0 failed |
| Root TypeScript check | `npx tsc --noEmit` | Passed (exit code 0) |
| Tap Web TypeScript check | `npm run tap:typecheck` | Passed (exit code 0) |
| Tap Web test suite | `npm run tap:test` | Passed: 145 passed, 0 failed |
| Classic Web TypeScript check | `npm run web:typecheck` | Passed (exit code 0) |
| Combined Web + Tap production build | `npm run web:build` | Passed (`@cli-manager/web` 7.12s, `@cli-manager/web-tap` 5.64s) |
| Architecture line/layer check | `npm run check:architecture -- --strict` | Passed: 1587 source files; 0 above 2000 lines; 0 new violations (strict) |
| GitNexus change analysis | `node .gitnexus/run.cjs detect-changes --scope all --repo .` | Checked: 51 files, 44 symbols, 15 processes (`risk: high` across workspace) |

### Additional Manual Walkthrough Items
- Paste/upload images in Tap Composer (image-only & image+text), verify 56×56 thumbnail strip, remove `×`, lightbox preview (`Escape`, scrim click, close button), and absence of raw host paths in the textarea and Conversation prompt cards.
- Verify live `"正在思考…"` / `"Thinking…"` indicator immediately after sending a message, transition to active step summary, and clearing upon answer or 15s idle timeout, plus light/dark theme and `zh-CN`/`en-US` parity.
