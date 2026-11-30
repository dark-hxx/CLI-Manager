# V1.5.4 · Hook 外部终端隔离与策略开关验证记录

## 前端验证

1. `npx tsc --noEmit`：通过（`TSC_EXIT=0`）。
2. `npm run check:architecture -- --strict`：通过（`Architecture: 1566 source files; 0 above 2000 lines; 0 new violations (strict).`）。
3. `node --test scripts/externalHookPolicy.test.mjs scripts/terminalHookBinding.test.mjs scripts/antigravityHookUi.test.mjs scripts/kimiHookFrontend.test.mjs scripts/piHookNotification.test.mjs scripts/codexHookIsolation.test.mjs scripts/wslHookIdentity.test.mjs`：56/56 全部通过（0 失败，0 跳过）。
   - `scripts/externalHookPolicy.test.mjs`（2 项）：校验 `hookAcceptExternalEvents` 默认 `false`、严格 `=== true` 迁移、`SETTING_BACKUP_POLICY` 归为 `"preferences"`、`agent-integrations` 双语文案与 `HookSettingsPage` 绑定；并通过抽取 `App.tsx` 真实 `claude-hook-notification` 监听函数验证关闭时静默拦截大小写 `external:*`（含 `Stop`、`PermissionRequest`、`SubagentStart`）、放行托管 `tab-1`，以及开启后恢复外部通知。
4. `node --test scripts/settingsDialog.test.mjs scripts/settingsFocus.test.mjs scripts/settingsPresentation.test.mjs`：7/7 全部通过。

## 后端验证（`src-tauri`）

1. `cargo check --manifest-path src-tauri/Cargo.toml --lib --bins`：通过（退出码 0）。
   - 注：`cargo check --manifest-path src-tauri/Cargo.toml --bins --tests` 在既有未改动的集成测试 `src-tauri/tests/web_listener.rs:74` 因缺失 `Config::sync_admin_credentials` 字段报错（主干既有问题，未改动）。
2. 定向 `cargo test --manifest-path src-tauri/Cargo.toml --lib`（全部 0 失败、0 跳过）：
   - `hook_external_policy`：2/2 通过（`external:` 前缀大小写与空白判定、`settings.json` 缺失/损坏/非布尔 fail-closed 读取）。
   - `hook_client`：12/12 通过（含 `resolve_hook_tab_id_gates_external_events_and_preserves_managed_tabs`）。
   - `claude_hook`：42/42 通过（含 `external_tab_policy_gates_intake_and_marks_notification_job`，并保留 `antigravity` `external:antigravity` 返回 `400`、`pi_admission`、`approval_tests`、`remote_tests`）。
   - `third_party_notification`：13/13 通过（含 `external_jobs_respect_accept_external_events_policy`）。
   - `daemon::server::tests`：27/27 通过（含 `external_hooks_never_activate_app_for_background_restore`）。

## 变更收尾检查

1. `git diff --check`：通过（`DIFF_CHECK_EXIT=0`，无空白错误或冲突标记）。
2. `node .gitnexus/run.cjs detect-changes --scope all --repo .`：`Changes: 15 files, 39 symbols`，`Affected processes: 137`，`Risk level: critical`（触及共享 `settingsStore.ts`、`App.tsx` 与 `daemon/server.rs`）；已由上述定向测试、`tsc` 与严格架构检查交叉验证。

