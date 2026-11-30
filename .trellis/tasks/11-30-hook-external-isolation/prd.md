# V1.5.4 · Hook 外部终端隔离与策略开关（PRD）

## 背景与根因

### 用户现象
CLI-Manager 安装的 Hook 写入到对应 CLI 的全局配置文件中（如 `~/.claude/settings.json`、`~/.codex/hooks.json`、`~/.kimi-code/config.toml`、`~/.grok/settings.json`）。当用户在外部终端或 IDE 中使用这些 Agent 时，即使 CLI-Manager 中未打开任何终端，主界面仍会收到 `Codex CLI 已完成 · 来自：Codex CLI` 等 Toast、任务栏闪烁、系统通知或第三方 Webhook 通知。

### 根因陈述
问题位于 `__hook` 客户端与本地 Hook 接收/派发边界（`src-tauri/src/features/hooks/client.rs`、`claude.rs`、`daemon/server.rs`、`notifications/service/dispatcher.rs` 及前端 `src/app/App.tsx`）：
- Antigravity CLI、Pi Agent、OpenCode 均要求存在宿主 PTY 注入的 `CLI_MANAGER_TAB_ID` / 回调环境变量，缺失时立即静默退出；
- 而 Claude / Codex / Kimi / Grok 共用的 `__hook` 客户端（`client.rs`）在缺失 `CLI_MANAGER_TAB_ID` 时主动合成 `external:<source>[:<session>]`，并通过读取 `daemon.json`/`daemon.dev.json` 发现文件向运行中的 CLI-Manager 上报；同时后端接收端、Daemon、第三方通知派发器与前端监听回调均默认放行 `external:*` 载荷。

## 场景矩阵检查（fix-triage-guide §5）

| 维度 | 场景与行为结论 |
|---|---|
| 窗口焦点 / 最小化 / 托盘 | 默认关闭外部 Hook 时，外部 CLI 完成/审批不再触发应用内 Toast、任务栏闪烁、系统通知、第三方通知，也不会由 `maybe_activate_app_for_hook` 误拉起窗口。 |
| 后台任务模式 | 即使 app 退出前转为后台模式、前端断开连接，daemon 内 `delivery_sink` 与 `dispatcher` 仍拦截 `external:*`（当策略关闭），且即使开启外部开关，`maybe_activate_app_for_hook` 也永不拉起 `external:*`（无对应 daemon 会话可恢复）。 |
| 多会话 / 分屏 / Workspan | 托管 PTY（含分屏、普通 Shell 内手动运行 CLI 走共享 daemon 恢复等）拥有 `CLI_MANAGER_TAB_ID`（或走精确/路径恢复时非 `external:*` 情况）保持原状；注意当开启 `hookAcceptExternalEvents` 时，原有 `resolveCliHookTarget` 的 `external:*` 绑定与去重逻辑维持不变。 |
| 运行环境（本地 / WSL / SSH） | 托管本地与 WSL PTY 均通过环境注入（及 `WSLENV`）携带 `CLI_MANAGER_TAB_ID`，在默认关闭外部 Hook 时正常上报且保留 daemon 重启发现回退；外部 WSL/本地进程在默认模式于源头或接收端静默丢弃；SSH 走 `ssh-agent` 携带真实 `tabId`，不受影响。 |
| 旧版可执行文件复用 | 若全局配置中的 Hook 命令指向旧版 `cli-manager.exe` 仍回传 `external:*`，接收端 `claude.rs`、Daemon `server.rs`、第三方通知 `dispatcher.rs` 与前端 `App.tsx` 仍统一按策略拦截。 |
| CLI Hook 状态 | 各 CLI 是否安装 Hook、是否启用单个工具桥接开关均独立于外部 Hook 策略；关闭外部 Hook 不卸载或改写任何用户的全局 CLI 配置文件。 |

## 发现清单（Code Touchpoints）

- **新增共享策略模块**：`src-tauri/src/features/hooks/external_policy.rs`（注册于 `src-tauri/src/lib.rs`）
- **方案 1（源头门禁）**：`src-tauri/src/features/hooks/client.rs`
- **方案 2（后端接收与派发防御）**：
  - `src-tauri/src/features/hooks/claude.rs`
  - `src-tauri/src/infrastructure/daemon/server.rs` + `src-tauri/src/infrastructure/daemon/server/tests.rs`
  - `src-tauri/src/features/notifications/service/model.rs` + `dispatcher.rs`
- **方案 2（前端配置、同步、UI、过滤与测试）**：
  - `src/shared/preferences/settingsStore.ts`
  - `src/features/sync/lib/syncSettings.ts`
  - `src/shared/i18n/messages/agent-integrations.zh-CN.ts` / `en-US.ts`
  - `src/features/settings/components/HookSettingsPage.tsx`
  - `src/app/App.tsx`
  - `scripts/externalHookPolicy.test.mjs`
- **已核查无关或保留兼容的触点**：
  - `src-tauri/src/features/hooks/antigravity_client.rs`、`pi_extension.ts`、`cli-manager-hook.js`（本来即强制校验 `CLI_MANAGER_TAB_ID`，保持仅托管终端语义）
  - `src-tauri/src/features/hooks/settings/*`（安装/卸载逻辑无需改动）
  - `src/features/terminal/store/terminalHookBinding.ts`（开启外部开关时保留既有 `external:*` 兜底绑定测试契约）
  - `src/features/terminal/api/replayStore.ts`（上游 `App.tsx` 拦截后不再收到 `external:*`，同时保留开启开关后的既有回放分类支持）

## 验收标准

1. 新增偏好 `hookAcceptExternalEvents`，默认 `false`（仅托管终端），持久化于 `settings.json`，同步策略归为 `"preferences"`。
2. 默认关闭时：
   - 无 `CLI_MANAGER_TAB_ID`（或 `CLI_MANAGER_TAB_ID` 为 `external:*`）调用 `__hook` 直接静默成功退出（`exit 0`），不读 stdin、不读 `daemon.json`、不写 `hook-client.log`；
   - 托管终端（携带非 `external:*` 的 `CLI_MANAGER_TAB_ID`）正常上报，且保留 daemon 重启后通过 `daemon.dev.json`/`daemon.json` 发现当前端口的能力；
   - 即使收到旧版客户端发来的 `external:*` HTTP 请求，后端 `claude.rs` 直接返回 `204` 不进入仲裁/广播/第三方通知；Daemon / 第三方通知派发器 / 前端 `App.tsx` 亦作为纵深防线静默拦截；
   - `maybe_activate_app_for_hook` 永不对 `external:*` 触发窗口拉起。
3. 用户在「设置 → Hook → Hook 通知」开启「接收外部终端 Hook」后，Claude/Codex/Kimi/Grok 的外部事件恢复上报与通知。
4. 中英文文案同步完整，类型检查、架构行数红线检查、Node 与 Rust 定向测试全部通过。
