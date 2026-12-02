# Verification: Tap CLI Adapter Registry, Interrupt Turn Folding, Unified 20 MiB Upload & Model/Effort Switch

## Isolated Build Workaround Note
- All `src-tauri` Cargo checks and tests were executed with `--target-dir "$env:TEMP\cli-manager-verify"` to bypass the `os error 32` file lock on `src-tauri\target\debug\resources\conpty\x64\OpenConsole.exe` held by the user's running dev `cli-manager.exe` (PID 39964) and `OpenConsole.exe` (PIDs 33444, 37288, 47036).

## Automated Verification Commands & Observed Results

| Check | Command | Result |
|---|---|---|
| Protocol unit tests | `cargo test --manifest-path crates/web-protocol/Cargo.toml` | Passed: 8 passed, 0 failed |
| Web server unit & integration tests | `cargo test --manifest-path apps/server/Cargo.toml` | Passed: 80 passed, 0 failed (66 lib + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static`) |
| Tauri Rust check (isolated target dir) | `cd src-tauri; cargo check --target-dir "$env:TEMP\cli-manager-verify"` | Passed (exit code 0) |
| Model catalog unit tests (isolated target dir) | `cd src-tauri; cargo test --lib model_catalog --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 6 passed, 0 failed |
| Agent capabilities unit tests (isolated target dir) | `cd src-tauri; cargo test --lib agent_capabilities --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 9 passed, 0 failed |
| Web device tests (isolated target dir) | `cd src-tauri; cargo test --lib web_device --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 23 passed, 0 failed |
| Web daemon tests (isolated target dir) | `cd src-tauri; cargo test --lib web_daemon --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 18 passed, 0 failed |
| History `parse_message` tests (isolated target dir) | `cd src-tauri; cargo test --lib parse_message --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 9 passed, 0 failed |
| Attachment read security tests (isolated target dir) | `cd src-tauri; cargo test --lib file_read_attachment --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 2 passed, 0 failed |
| Filesystem command library tests (isolated target dir) | `cd src-tauri; cargo test --lib commands::fs --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 59 passed, 0 failed |
| History command library tests (isolated target dir) | `cd src-tauri; cargo test --lib commands::history --target-dir "$env:TEMP\cli-manager-verify"` | Parallel run hit 1 pre-existing shared-cache race (`316 passed; 1 failed; 1 ignored` on `session_file_cache::full_scan_refreshes_per_source_session_file_cache` at `session_file_cache.rs:15`, because concurrent tests call `invalidate_history_caches()` at `index_cache.rs:54-58` clearing `SESSION_FILES_CACHE`). Isolated `commands::history::tests::session_file_cache` passed (`1 passed, 0 failed`), and serialized `commands::history -- --test-threads=1` passed (`317 passed, 0 failed, 1 pre-existing ignored` (`index_memory_probe`)). |
| Bridge menu & transcript integration tests | `node --test src/features/terminal/lib/webManagement.menu.test.mjs src/features/terminal/lib/webTerminalTranscript.integration.test.mjs` | Passed: 8 passed, 0 failed |
| Root TypeScript check | `npx tsc --noEmit` | Passed (exit code 0) |
| Tap Web TypeScript check | `npm run tap:typecheck` | Passed (exit code 0) |
| Tap Web test suite | `npm run tap:test` | Passed: 159 passed, 0 failed |
| Classic Web TypeScript check | `npm run web:typecheck` | Passed (exit code 0) |
| Combined Web + Tap production build | `npm run web:build` | Passed (exit code 0; `@cli-manager/web` + `@cli-manager/web-tap`) |
| Architecture line/layer check | `npm run check:architecture -- --strict` | Passed: 1600 source files; 0 above 2000 lines; 0 new violations (strict) |
| GitNexus change analysis | `node .gitnexus/run.cjs detect-changes --scope all --repo .` | Passed (exit code 0; `Changes: 62 files, 96 symbols`, `Affected processes: 15`, `Risk level: high`) |
| Classic Web diff check | `git diff --stat apps/web/` | Empty (`apps/web/` untouched) |

## Round 3 Verification (Unbound Model Catalog, Alias Resolution, Startup Busy Fix, Model Popover Refresh, Sidebar Tree & Launchers)

| Check | Command | Result |
|---|---|---|
| Tauri Rust check (isolated target dir) | `cd src-tauri; cargo check --target-dir "$env:TEMP\cli-manager-verify"` | Passed (exit code 0; bypassed `src-tauri\target\debug` `OpenConsole.exe` lock from live `cli-manager.exe`) |
| Model catalog unit tests (isolated target dir) | `cd src-tauri; cargo test --lib model_catalog --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 8 passed, 0 failed (`0.17s`) |
| Agent capabilities unit tests (isolated target dir) | `cd src-tauri; cargo test --lib agent_capabilities --target-dir "$env:TEMP\cli-manager-verify"` | Passed: 11 passed, 0 failed (`0.03s`) |
| Web server unit & integration tests | `cargo test --manifest-path apps/server/Cargo.toml` | Passed: 80 passed, 0 failed (66 lib + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static`) |
| Root TypeScript check | `npx tsc --noEmit` | Passed (exit code 0) |
| Tap Web TypeScript check | `npm run tap:typecheck` | Passed (exit code 0) |
| Tap Web test suite | `npm run tap:test` | Passed: 163 passed, 0 failed |
| Classic Web TypeScript check | `npm run web:typecheck` | Passed (exit code 0) |
| Combined Web + Tap production build | `npm run web:build` | Passed (exit code 0; `@cli-manager/web` + `@cli-manager/web-tap`) |
| Architecture line/layer check | `npm run check:architecture -- --strict` | Passed: 1600 source files; 0 above 2000 lines; 0 new violations (strict) |
| GitNexus change analysis | `node .gitnexus/run.cjs detect-changes --scope all --repo .` | Passed (exit code 0; `Changes: 62 files, 96 symbols`, `Affected processes: 15`, `Risk level: high`) |
| Classic Web diff check | `git diff --stat apps/web/` | Empty (`apps/web/` untouched) |
