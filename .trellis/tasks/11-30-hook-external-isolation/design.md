# V1.5.4 · Hook 外部终端隔离与策略开关（Design）

## 1. 架构分层（4 层防御）

```text
CLI 全局配置触发 cli-manager __hook
  │
  ├─ [第 1 层 · 源头门禁] hooks/client.rs::try_notify
  │    ├─ CLI_MANAGER_TAB_ID 存在且非 external:* ──▶ 正常读 stdin 上报（保留 env + daemon.json 发现回退）
  │    └─ 缺失或 external:* ──▶ 读 settings.json::hookAcceptExternalEvents
  │         ├─ false（默认）──▶ 直接 Ok(()) 退出 0（不读 stdin、不连 daemon、不写日志）
  │         └─ true ──▶ 合成 external:<source>[:<sessionId>] 继续上报
  │
  ├─ [第 2 层 · HTTP 接收] hooks/claude.rs::handle_stream
  │    └─ is_external_tab_id(&payload.tab_id) && !external_hook_events_enabled()
  │         ──▶ 返回 204 No Content 并丢弃（不入去重集、不查 goal、不进 ApprovalArbiter、不广播）
  │
  ├─ [第 3 层 · Daemon 与第三方派发] daemon/server.rs & notifications/service/dispatcher.rs
  │    ├─ delivery_sink: 再次拦截关闭态下的 external:*；maybe_activate_app_for_hook 永不处理 external:*
  │    └─ dispatcher::process_job: HookNotificationJob.is_external 受 DispatcherSettings.accept_external_events 门控
  │
  └─ [第 4 层 · 前端接收] src/app/App.tsx
       └─ !agy && /^external:/i.test(payload.tabId) && !hookAcceptExternalEvents ──▶ 直接 return
```

## 2. 共享 Rust 策略模块（`hooks/external_policy.rs`）

- 常量 `HOOK_ACCEPT_EXTERNAL_EVENTS_KEY = "hookAcceptExternalEvents"`。
- `is_external_tab_id(tab_id: &str) -> bool`：去除前后空白后以 ASCII 大小写不敏感方式判定 `external:` 前缀。
- `read_external_hook_events_enabled(settings_path: &Path) -> bool`：同步读取 `settings.json`，仅当 JSON 对象中 `hookAcceptExternalEvents` 精确为布尔 `true` 时返回 `true`；文件缺失、IO 错误、解析失败、类型非布尔一律 fail-closed 返回 `false`。
- `external_hook_events_enabled() -> bool`：通过 `crate::app_paths::cli_manager_data_dir()` 定位 `settings.json` 并调用 `read_external_hook_events_enabled`。

## 3. 前端配置、Sync 与设置页

- **Settings 字段**：`hookAcceptExternalEvents: boolean`（默认值 `false`，加载迁移严格使用 `entries.hookAcceptExternalEvents === true`）。
- **同步策略**：`SETTING_BACKUP_POLICY.hookAcceptExternalEvents = "preferences"`。
- **UI 位置**：`HookSettingsPage.tsx` 的「Hook 通知（`notifications`）」折叠区顶部，使用 `SettingsSwitchRow` + `<Divider />` 分隔，开关下方为原有的系统通知与第三方通知设置；更新折叠区副标题文案 `settings.hooks.notificationsSection.description` 以准确概括外部 Hook 范围与通知派发。
- **文案说明**：在开关说明中明确提示「默认关闭，仅处理 CLI-Manager 内置终端触发的 Hook；开启后接收外部终端/IDE 中运行的 Claude、Codex、Kimi、Grok 事件（Antigravity、Pi、OpenCode 仅限内置终端）」。

## 4. 兼容性与约束

- **文件行数控制**：将公共逻辑下沉到 `hooks/external_policy.rs`，严格控制 `settingsStore.ts`、`App.tsx`、`claude.rs` 行数不超过 2000 行红线。
- **AST 回归测试兼容**：`App.tsx` 中在 `if (agy && !agyTabId) return;` 之后引入 `!agy && /^external:/i.test(...)` 门控，确保 `scripts/antigravityHookUi.test.mjs` 沙盒中执行 `antigravity` 事件时因 `!agy` 短路而无需额外注入 `useSettingsStore`。
- **已知边界**：
  - 开关开启态下，若外部进程在 WSL 中触发且未通过 `WSLENV` 传递 `USERPROFILE`/`LOCALAPPDATA`，Windows 可执行文件在 WSL interop 下可能无法定位到宿主 `settings.json`；默认关闭态与所有托管 WSL PTY（均携带 `CLI_MANAGER_TAB_ID`）不受影响。
  - 若开启后同一设备同时存在旧版 `cli-manager.exe` 回调，第 2/3/4 层仍以当前实例读取到的 `hookAcceptExternalEvents` 为准。
