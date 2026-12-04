# Verification: Web-Tap Terminal Close/Reflow Fixes, Icons & Claude/Codex Cross-Layer Fixes

- **Target Release**: `V1.5.4`
- **Status**: Verified & Completed (2026-12-03, Board `#31`)

## 1. Automated Checks

- [x] **JS/TS tests**: `node --test apps/web-tap/src/*.test.mjs src/features/terminal/lib/webTerminalTranscript.integration.test.mjs src/features/terminal/lib/webTerminalModels.test.mjs scripts/resumeCliArgs.test.mjs scripts/historyResumeProject.test.mjs scripts/webTerminalSkills.test.mjs` → **241 passed, 0 failed**
- [x] **Desktop TypeScript**: `npx tsc --noEmit` → **exit 0**
- [x] **Web-Tap TypeScript**: `npx tsc --noEmit -p apps/web-tap/tsconfig.json` → **exit 0**
- [x] **Web-Tap build**: `npm --prefix apps/web-tap run build` → **exit 0** (built `../web/dist/tap` in 5.55s; gitignored, no tracked files dirtied)
- [x] **Architecture strict check**: `npm run check:architecture -- --strict` → **exit 0** (`1608 source files; 0 above 2000 lines; 0 new violations (strict)`)
- [x] **Rust `src-tauri` compile check**: `cd src-tauri && cargo check` → **exit 0**
- [x] **Rust `src-tauri` targeted post-fix suite** (`live_transcript`, `model_catalog`, `web_conversation`, `suppresses_local_non_llm`, `claude_launcher_args`, `codex_approval_response`, `usage_stats`, `session_pipeline`): **117 passed, 0 failed, 1 ignored**
- [x] **Rust `src-tauri` full lib suite** (`cargo test --lib`): **1767 passed, 1 failed, 16 ignored** — sole failure is pre-existing Windows-only `device_identity::tests::file_uri_decodes_escaped_path` (`src-tauri/src/device_identity.rs:118`, untouched since commit `169c3d43`, Unix `file:///tmp/...` URI fails `Url::to_file_path()` on Windows); 0 failures in any modified area
- [x] **Rust `crates/web-protocol`**: `cargo test` → **8 passed, 0 failed**
- [x] **Rust `apps/server`**: `cargo check && cargo test` → **exit 0; 80 passed, 0 failed** (66 unit + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static`)
- [x] **Diff hygiene**: `git diff --check` → **exit 0**
- [x] **GitNexus change analysis**: `node .gitnexus/run.cjs detect-changes --scope all --repo CLI-Manager` → **exit 0** (`Changes: 49 files, 78 symbols`, `Affected processes: 0`, `Risk level: low`, complete / non-truncated)

## 2. Issue-by-Issue Verification Summary

### Issue #1: Web-Tap Terminal Close & Reflow/Native Flicker
- [x] Single/multi-session close reconciliation (`applyWorkspace`, `pendingCloses`, 10s TTL `pendingStarts`, optimistic `end(id)`, WS `ready` close retry, URL & `localStorage` cleanup, open-tab `exited` retention) verified in `useWorkspace.ts` & `workspaceCapabilities.test.mjs`
- [x] Desktop `useWebDeviceBridge` `terminalBridges` & `terminalOutputSequences` disposal on local tab close verified
- [x] `.is-mirrored` (`!webOwned`) / `.is-reading` (paint-only) geometry decoupling + 2-col hysteresis + `!connected` size-owner guard verified in `Terminal.tsx`, `session.css`, and `nativeCommand.test.mjs` (0 oscillation across 6 simulated `ResizeObserver` frames)

### Issue #2: Web-Tap Claude Code & Codex Icons & Mascots
- [x] `AgentMascot.tsx` official Clawd (`#d97757`, 4 legs flush on `y=20`, `#1c1410` eyes) & Codex Blossom-Prompt sprites + 1px sleep `zZ` clearance verified
- [x] `AgentIcon.tsx` frameless inline SVGs (`aria-hidden="true"`, `focusable="false"`, per-instance `useId()` gradient IDs) and `CliToolIcon` / `TerminalSquare` fallback preserved
- [x] Desktop `src/shared/ui/CliToolIcon.tsx` confirmed untouched
- [x] `apps/web-tap/DESIGN.md` & `agentMascot.test.mjs` updated and passing (42/42 in mascot/conversation/completion/tree suites)

### Issue #3: Claude Code & Codex Cross-Layer Integration Fixes (#1–#10)
- [x] `#1` [P0] WSL live transcript (`wslDistroName`, `resolve_live_config_dir`, `cwd_matches_live_project`) & session-scoped `CLAUDE_CONFIG_DIR` / `CODEX_HOME` / `project.cli_config_root` + `useWebDeviceBridge` `pathsMatchLocalOrWsl` verified
- [x] `#2` [P0] `providerSwitching.ts` Codex word/executable boundary matching + `WorkspaceTerminalSummary.cli_tool` (`crates/web-protocol`, `apps/server` `<= 64`-byte validation) + canonical `"claude" | "codex"` normalization across all 5 desktop bridge sites + `SessionView` / `Sidebar` / `Inspector` `session.cliTool ?? project.source` parity (`interruptBytes` `\x1b` preserved)
- [x] `#3` [P1] Model catalog provider/settings/profile/project layering (`claudeSettingsPath`, `codexProfileName`, `codexConfigOverrides` with post-I/O context guard, per-agent scoped `parse_launch_args(raw, agent)`), Claude `ANTHROPIC_MODEL` & alias resolution without `modelPicker`, Codex `visibility == "hide"` filtering & `defaultEffort`, explicit empty `efforts: []` preservation verified
- [x] `#4` [P1] `modelSwitchSetsEffort` preventing Claude optimistic effort fabrication, Codex unknown effort non-downgrade (uses `defaultEffort` or omits), runtime model & effort tracking in `live_transcript_reader.rs` & `scanner.rs` for `*-codex`/`o3` & effort-only `turn_context` verified
- [x] `#5` [P1] Claude `tool_result.is_error` → `TranscriptPart.isError` → `tools.ts` (excluded from `turnChanges`) & Codex `event_msg.turn_aborted` projection (deduped against adjacent `response_item`) verified
- [x] `#6` [P1] Anchored `is_injected_prompt_content` preserving real user prompts quoting XML/skill tags verified
- [x] `#7` [P1] Per-source `hooks/client.rs` slash-command suppression (`/compact`, `/init` un-suppressed; Claude `/effort`/`/exit`/`/quit` & Codex `/new`/`/diff`/`/reasoning`/`/approvals`/`/ps`/`/personality`/`/exit`/`/quit` suppressed) verified
- [x] `#8` [P2] `parse_task_notifications` attributes, nested `</result>`, batched multi-block, and `failed`/`error` `is_error` support verified
- [x] `#9` [P2] `web_conversation.rs` v1/v2 Codex approval handling (`execCommandApproval`, `applyPatchApproval`) + `cli_user_input_unsupported` + Claude conflicting/bypass `launch_args` sanitization verified
- [x] `#10` [P2] Line-isolated `TerminalHandle.controlCommand` (`\x15\x0b` draft clear, plain single-line write, disconnect generation guard) + `SessionView` / `useSessionModels` 10s confirmation timeout & rollback + bilingual `zh-CN`/`en-US` error feedback verified

## 3. Round-1 Audit Remediation (Board `#28` → `#29` / `#30` → `#31`)

- `@web-cli-fixer`: normalized raw `session.cliTool` to canonical `"claude" | "codex"` across all 5 desktop bridge sites (`useWebDeviceBridge.ts`, `webManagement.ts`, `webTerminalModels.ts`, `webTerminalSkills.ts`), added `codexConfigOverrides` to post-I/O context guard, and aligned `Sidebar.tsx` & `Inspector.tsx` with `session.cliTool ?? project.source`.
- `@claude-codex-auditor`: scoped `parse_launch_args(raw, agent)` per `AgentKind` in `model_catalog.rs` so Claude boolean `-c`/`-p` no longer swallow following `--model`/`--settings` overrides.

## 4. Static & Policy Audits

- [x] i18n parity (`zh-CN` / `en-US`) in `apps/web-tap/src/i18n.ts` (`effortNone`, `effortMinimal`, `modelSwitchFailed`, `modelSwitchUnconfirmed`), 0 hardcoded user-visible strings
- [x] Exact Rust ↔ TS `camelCase` IPC/JSON contract parity (`wslDistroName`, `claudeConfigDir`, `codexConfigDir`, `claudeSettingsPath`, `codexProfileName`, `codexConfigOverrides`, `cliTool`, `isError`, `defaultEffort`, explicit `efforts: []`)
- [x] Hand-written source file length <= 2000 physical lines (`npm run check:architecture -- --strict`: 1608 files, 0 above 2000 lines, 0 violations)
- [x] `apps/web-tap` scope isolation (0 imports from `apps/web` UI/state)

## 5. Release & Documentation Checklist

- [x] `CHANGELOG.md` updated under `V1.5.4` (`## [V1.5.4] - 2026-12-03`)
- [x] `docs/功能清单.md` updated under `V1.5.4` (`## [V1.5.4] - 2026-12-03`) in matching functional sections
- [x] `.trellis/tasks/12-03-tap-terminal-icons-cli-fixes/task.json` status updated to `completed`

## 6. Follow-up Batch: Web-Tap Untruncated Replies, CJK Markdown, Live Auto-Expand & Chat Layout (2026-12-03)

- [x] **Web-Tap tests**: `cd apps/web-tap && npm test` → **196 passed, 0 failed** (including CJK punctuation-adjacent Markdown tests, auto-expand/collapse-on-answer state machine tests, reasoning Markdown tests, and chat-style `AgentIcon` avatar + `.tap-agent-bubble` tests)
- [x] **Web-Tap build**: `cd apps/web-tap && npm run build` (`tsc --noEmit && vite build`) → **exit 0** (7.16s)
- [x] **TS transcript unit & integration tests**: `node --test src/features/terminal/lib/webTerminalTranscript.test.mjs src/features/terminal/lib/webTerminalTranscript.integration.test.mjs` → **17 passed, 0 failed** (including >1 MiB untruncated reply & oversized single-message pagination tests)
- [x] **Desktop TypeScript**: `npx tsc --noEmit` → **exit 0**
- [x] **Architecture strict check**: `npm run check:architecture -- --strict` → **exit 0** (`1609 source files; 0 above 2000 lines; 0 new violations (strict)`)
- [x] **Rust `src-tauri` check & live_transcript suite + differential parity**: `cd src-tauri && cargo check` → **exit 0**; `cargo test --lib live_transcript` → **21 passed, 0 failed**; `node scripts/verifyTapTranscriptProjection.mjs` → **4 differential cases passed**
- [x] **Rust `apps/server` check & tests**: `cd apps/server && cargo check && cargo test` → **exit 0; 80 passed, 0 failed** (`66 unit + 7 auth_reliability + 6 reconnect + 1 tap_static`)
- [x] **Diff hygiene & GitNexus change analysis**: `git diff --check` → **exit 0**; `node .gitnexus/run.cjs detect-changes --scope all --repo CLI-Manager` → **exit 0** (`Changes: 59 files, 83 symbols`, `Affected processes: 0`, `Risk level: low`)

## 7. Batch 2 & Batch 3: Resizable Width, Model Selector Optimization, Live Compact Process, Recap Card & Send/Stop Reconciliation (2026-12-03)

- [x] **Web-Tap tests**: `cd apps/web-tap && npm test` → **204 passed, 0 failed** (`4770.6198ms`, covering `clampWidth`, `modelPicker.ts` normalization & sorting, `Turn.recaps` grouping, `isTurnCompleteForLiveFold`, `Conversation.tsx` resize & recap rendering, and `suppressedRunningCycle` / transcript idle reconciliation)
- [x] **Web-Tap build**: `cd apps/web-tap && npm run build` (`tsc --noEmit && vite build`) → **exit 0** (`21.06s`, `2315 modules transformed`, refreshed `apps/web/dist/tap/`)
- [x] **TS transcript & terminal status tests**: `node --test src/features/terminal/lib/webTerminalTranscript.test.mjs src/features/terminal/lib/webTerminalTranscript.integration.test.mjs src/features/terminal/lib/terminalStatus.test.mjs` → **19 passed, 0 failed** (`1083.1615ms`, covering `role: "system"` / `kind: "recap"` projection and `resolveDaemonAttachTaskStatus` returning `"none"` when `attach.taskStatus` is absent)
- [x] **Desktop TypeScript**: `npx tsc --noEmit` → **exit 0**
- [x] **Architecture strict check**: `npm run check:architecture -- --strict` → **exit 0** (`Architecture: 1611 source files; 0 above 2000 lines; 0 new violations (strict).`)
- [x] **Rust `src-tauri` check & `live_transcript` tests + differential parity**: `cd src-tauri && cargo check --target-dir target/test-lib && cargo test --lib live_transcript --target-dir target/test-lib` → **exit 0** (`22 passed; 0 failed; 0 ignored; 1765 filtered out; finished in 19.47s`, using isolated `target/test-lib` because default `target/debug` was held by a running desktop process); `node scripts/verifyTapTranscriptProjection.mjs <tmp>` → **exit 0** (`4 differential cases passed`)
- [x] **Diff hygiene & GitNexus index + change analysis**: `git diff --check` → **exit 0**; `node .gitnexus/run.cjs analyze --index-only` → **exit 0** (`175.1s`, `36,896 nodes | 118,359 edges | 1613 clusters | 300 flows`); `node .gitnexus/run.cjs detect-changes --scope all --repo CLI-Manager` → **exit 0** (`Changes: 63 files, 61 symbols`, `Affected processes: 299`, `Risk level: critical` due to additive fields on shared `WebWorkspaceSnapshot` / `TerminalTranscript` contracts)
