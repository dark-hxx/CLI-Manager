# Design: Tap CLI Adapter Registry, Interrupt Turn Folding, Unified 20 MiB Upload & Model/Effort Switch

## Root-Cause Statement
1. **Interrupt & Stuck Thinking Indicator**: `turns.ts` unconditionally treats every `role === "user"` transcript entry (including Claude's `[Request interrupted by user]` marker) as a new user prompt turn, while `Conversation.tsx` lacks a live execution-activity signal from the host (`TerminalStatus.activity`), leaving `"正在思考…"` waiting for a 15s idle timeout after interrupts or turn completion. Fixing this at the adapter/turn-projection boundary (`cliAdapters` + `turns.ts`) paired with host-pushed `TerminalStatus.activity` resolves both the false user bubble and stuck indicator at their sources.
2. **Scoped Model Catalog Discovery**: Model and effort options reside only in host-local or WSL-guest CLI config roots (`~/.claude/settings.json` + `settings.local.json`, `~/.codex/config.toml` + `model_catalog_json`/`models_cache.json`) alongside sensitive provider credentials. Placing a dedicated, allowlisted read-only extractor (`src-tauri/src/features/agents/model_catalog.rs`) behind `agent_model_catalog_read` and `webTerminalModels.ts` enforces canonical directory containment and prevents secret leakage across the Web boundary.
3. **20 MiB Attachment Transfer**: `/api/operations` imposes a 1 MiB Axum body limit appropriate for JSON RPCs, so arbitrary files up to 20 MiB require an isolated ephemeral staging route (`/api/attachments/upload` -> one-time Bearer `GET /api/device/attachments/{uploadId}`) plus host-side bounded download (`web_device_attachments.rs`).

## Scenario Matrix Coverage (§5)
| Dimension | Handling |
|---|---|
| Environment (Local Windows / Linux vs WSL vs SSH) | `agent_model_catalog_read` & `webTerminalModels.ts` route Local via canonical filesystem paths and WSL via `wsl.exe` bounded `head`/`realpath` inside guest `HOME`/`CODEX_HOME`/`CLAUDE_CONFIG_DIR`; SSH returns `available: false, reason: "unsupported"`. |
| Security & Path Containment | Codex `model_catalog_json` rejects `..`, control chars, symlink escapes, and paths outside canonical `config_root`. Claude/Codex extractors never serialize `ANTHROPIC_AUTH_TOKEN`, `apiKey`, `base_url`, `headers`, or unrelated `env` keys; model IDs/efforts reject CR/LF/NUL. |
| Session Binding & Context Drift | `executeTerminalModels` requires an active `cliSessionId` (`reason: "unbound"` otherwise) and revalidates terminal/CLI session identity after the `await invoke(...)` boundary. |
| Interrupt & Turn Projection | Claude/Codex adapters classify interrupt markers so `turns.ts` attaches `interrupted: true` to the active turn without creating a new user prompt bubble; `TerminalStatus.activity` (`running`/`idle`/`done`/`failed`/`attention`) immediately clears live working feedback. |
| Legacy Host Compatibility | `TerminalStatus.activity` is optional serde (`skip_serializing_if = "Option::is_none"`). When `"terminal.attach_file"` is absent from device capabilities, images <= 180 KiB fall back to `terminal.attach_image` and non-images report a localized upgrade notice. |
| Multi-session & Classic Web | Model/effort catalogs and `activity` are scoped per `sessionId`; `apps/web` stays untouched. |

## Discovery List (Code Touchpoints)
- **Tauri Agents / Model Catalog**:
  - `src-tauri/src/features/agents/model_catalog.rs` — Allowlisted Claude & Codex model/effort catalog reader with strict canonical `CODEX_HOME` containment and unit tests.
  - `src-tauri/src/features/agents/commands.rs` — Wire `#[path = "model_catalog.rs"] mod model_catalog;`, share `validate_inspect_fields`, export `agent_model_catalog_read`.
  - `src/features/terminal/lib/webTerminalModels.ts` — Export `executeTerminalModels`, bind context checks, merge `session.cliReasoningEffort`, enforce 100-model cap.
- **Protocol, Server & Desktop Device Bridge**:
  - `crates/web-protocol/src/lib.rs` — Optional `activity` on `TerminalStatus` frames.
  - `apps/server/src/attachments.rs`, `state.rs`, `lib.rs`, `ws.rs`, `api.rs` — 20 MiB ephemeral staging upload/download routes, `activity` validation, `"terminal.attach_file"` & `"terminal.models"` validation/capability mapping.
  - `src-tauri/src/commands/web_device_attachments.rs`, `web_device.rs`, `web_daemon.rs`, `lib.rs` — Staged attachment download command, `default_capabilities()`, command registration, `TerminalStatus.activity` wiring.
  - `src/shared/types/webBrowser.ts`, `src/shared/lib/webDevice.ts`, `src/shared/lib/webOperationLanes.ts`, `src/features/terminal/hooks/useWebDeviceBridge.ts`, `src/features/terminal/lib/webManagement.ts` — Bridge capability execution, `tabStatuses` activity subscription, `reads` lane routing for `terminal.models`.
- **Tap Web (`apps/web-tap/src/`)**:
  - `cliAdapters/{types.ts, claude.ts, codex.ts, generic.ts, index.ts}` — Extensible CLI adapter registry.
  - `turns.ts`, `Conversation.tsx`, `useWorkspace.ts`, `SessionView.tsx` — Interrupt folding, `activity` tracking, live thinking clear.
  - `Composer.tsx`, `ModelControls.tsx`, `useSessionModels.ts`, `input.ts`, `attachments.ts`, `protocol.ts`, `Terminal.tsx` — Send/Interrupt fusion, unified 20 MiB upload (click/paste/drop), AGY Model & Effort pickers.
  - `Sidebar.tsx`, `AgentIcon.tsx`, `format.ts`, `completion.ts`, `useComposerCompletion.ts`, `i18n.ts`, `session.css`, `chat.css` + Tap tests.
