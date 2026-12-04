# Design: Web-Tap Terminal Close/Reflow Fixes, Icons & Claude/Codex Cross-Layer Fixes

> 依据分诊闸机 `.trellis/spec/guides/fix-triage-guide.md` 产出根因陈述、发现清单与修复方案，汇总自调查记录（Board `#5`、`#6`、`#7`）。目标发布版本：`V1.5.4`。

---

## 1. Issue #1：Web-Tap 终端关闭残留与「文本重排 ↔ 原生画面」闪烁（Lane B · Root-Cause Fix）

### 1.1 根因陈述
1. **会话清单对账边界缺失（`apps/web-tap/src/useWorkspace.ts` + `src/features/terminal/hooks/useWebDeviceBridge.ts`）**：`useWorkspace` 在 `workspace.updated` / `refresh()` 更新 `workspace.terminals` 或在 `end(id)` 发送 `close` 时，未对 `mounted`、`activeId`、`states`、`stream`、URL hash 与 `localStorage` 执行对账清理；桌面端 `useWebDeviceBridge` 在本地关闭标签页时亦未释放对应 `terminalBridges` 项。会话被移除后 `SessionView` 找不到 `session`/`project`，退化为 `cli · 已结束` 并滞留页面。
2. **终端视口布局反馈环（`apps/web-tap/src/Terminal.tsx` + `apps/web-tap/src/session.css`）**：`Terminal.tsx` 将 `.is-mirrored` 绑定为 `!webOwned && !reading`。切换 `reading` 会改变 `.tap-terminal` padding、`FitAddon.proposeDimensions()` 计入的 `.xterm` 横向 padding（+20px）以及 `.tap-terminal-screen` 滚动条，导致 `host.current` 尺寸变化并再次触发 `ResizeObserver`。当 `term.cols` 落在 `(fitCols_mirrored + 2, fitCols_reader + 2]` 区间时，进入 60fps 无限 `reading` ↔ `!reading` 振荡（关闭触发 `controlMode: "desktop"` 或运行中切至「跟随桌面」皆会命中）。

### 1.2 发现清单（Discovery List）
- **需修改**：
  - `apps/web-tap/src/useWorkspace.ts`（`refresh`、`ready`/`workspace.updated`、`attach`、`start`、`end`）
  - `apps/web-tap/src/Terminal.tsx`（`resize`、`claimSizeOwner`、根 `className`、尺寸切换按钮）
  - `apps/web-tap/src/session.css`（`.tap-terminal` / `.is-mirrored` / `.is-reading` / `.tap-terminal-reader`）
  - `src/features/terminal/hooks/useWebDeviceBridge.ts`（`unsubscribeTerminals` 中释放已移除会话的 `terminalBridges`）
  - 测试：`apps/web-tap/src/workspaceCapabilities.test.mjs`、`apps/web-tap/src/nativeCommand.test.mjs`
- **已核查无需修改（纯消费者或协议正常）**：
  - `apps/web-tap/src/App.tsx`、`SessionView.tsx`、`SessionHeader.tsx`、`Sidebar.tsx`、`terminalViewport.ts`
  - `apps/server/src/ws.rs`、`src-tauri/src/commands/web_device.rs`、`src/features/terminal/store/terminalStore.ts`
  - 参考实现：`apps/web/src/useAppModel.ts`（`applyWorkspace` + `pendingCloseRef`）

### 1.3 场景矩阵与修复方案
- **单/多会话关闭**：单会话关闭 → 清空 `mounted`/`activeId`/`localStorage` 并重置 URL 为 `/tap/` 回到 Launchpad；多会话关闭当前活跃项 → `detach` + `stream.clear` + 删除 `states[id]` 并切至最近存活的已挂载会话（无剩余挂载则回 Launchpad）；关闭非活跃项 → 仅裁剪该项、保持当前 `activeId`。
- **防竞态机制**：引入 `pendingCloses`（防过期快照复活已关会话，WS `ready` 时重发 `close`）与短 TTL `pendingStarts`（防启动瞬间被旧快照误驱逐）；非数组 `workspace.terminals` 跳过裁剪；进程在**仍打开的桌面标签页**中退出时保留挂载并维持项目标题，禁用 `!connected` 时的 `claimSizeOwner`。
- **布局与渲染解耦**：`.is-mirrored` 仅绑定 `!webOwned`；新增 `.is-reading` 仅做纯背景重绘（`background: var(--term-bg)`），零 padding/尺寸/overflow 变动；`narrow` 判定增加 2 列滞回（`usingReader ? term.cols > fitCols : term.cols > fitCols + 2`）。

---

## 2. Issue #2：`apps/web-tap` Claude Code 与 Codex 图标及像素伙伴（Board `#5`）

### 2.1 触点与边界
- **范围严格限定在 `apps/web-tap/`**，保留桌面共享 `src/shared/ui/CliToolIcon.tsx` 不变。
- `Conversation.tsx`、`ConversationActivity.tsx`、`ConversationStep.tsx` 维持无头像排版风格，不新增消息头像。

### 2.2 SVG 设计规范
1. **`apps/web-tap/src/AgentMascot.tsx`（`viewBox="0 0 24 20"`, `shapeRendering="crispEdges"`）**：
   - `SPRITES.claude`：1:1 整数像素版官方 **Clawd**（`#d97757` 身体与短臂、4 条底边齐平 `y=20` 的腿、`#1c1410` 双眼，明暗主题均清晰）。
   - `SPRITES.codex`：源自官方 `codex-2` 的对称六瓣 **Blossom-Prompt** 像素伙伴（紫蓝三段渐变 `#9e95ff` → `#687eff` → `#3941e8`，居中白色 `>_` 提示符，双脚齐平 `y=20`，体量与 Clawd 平衡）。
   - `.tap-mascot-sleep` 上移 1px（`y=2..4`、`y=-1..1`），确保休眠 `zZ` 不与 Clawd 右上角重叠。
2. **`apps/web-tap/src/AgentIcon.tsx`（12–18px 内联无外框 SVG，`viewBox="0 0 24 24"`）**：
   - `claude-code`：直接渲染官方 Clawd `evenodd` path（`#D97757`），12px 下腿部与眼部仍锐利。
   - `codex`：直接渲染无白框官方 Blossom + `>_` path（`translate(2 2) scale(0.833333)` 20×20 安全区）并使用 `useId()` 隔离 `<linearGradient>`（`#968BFF` → `#6C84FF` → `#434DF5`）。
   - 其他 CLI 保持既有 `CliToolIcon` / `TerminalSquare` 回退。
3. **同步更新**：`apps/web-tap/src/agentMascot.test.mjs`、`apps/web-tap/DESIGN.md`。

---

## 3. Issue #3：Claude Code 与 Codex 跨层集成修复清单（10 项，Board `#7`）

| # | 级别 | 范围 | 根因摘要 | 核心改动触点（Rust / TS） |
|---|------|------|----------|---------------------------|
| 1 | **P0** | Claude & Codex | 实时记录与 Web 桥接使用简单字符串相等且丢弃会话级 `CLAUDE_CONFIG_DIR` / `CODEX_HOME` / `cli_config_root` 与 WSL 分发版，未复用 WSL 感知匹配 `session_matches_project_path`。 | Rust: `features/history/live_transcript_reader.rs`, `live_transcript.rs`<br>TS: `src/features/terminal/lib/webManagement.ts`, `hooks/useWebDeviceBridge.ts` |
| 2 | **P0** | Claude & Codex | `getProviderSwitchAppType` 仅精确匹配 `cliTool === "codex"`，且 `WorkspaceTerminal` 丢失运行时 `session.cliTool`，导致会话退化为 `genericAdapter` 并把中断键发成 `\x03`（Ctrl+C）。 | TS: `src/features/providers/api/providerSwitching.ts`, `hooks/useWebDeviceBridge.ts`, `apps/web-tap/src/protocol.ts`, `SessionView.tsx`, `Sidebar.tsx`, `SessionHeader.tsx` |
| 3 | **P1** | Claude & Codex | 模型目录未分层加载提供商覆盖（`providerSnapshot`/`--settings`/`--profile`/`launch_args`）、`ANTHROPIC_MODEL`、项目级配置与 Codex `visibility`/`default_reasoning_level`，且将显式空 `efforts: []` 当作未定义回退默认列表。 | Rust: `features/agents/model_catalog.rs`<br>TS: `src/features/terminal/lib/webTerminalModels.ts`, `apps/web-tap/src/useSessionModels.ts` |
| 4 | **P1** | Claude & Codex | `switchModel` 在 Claude 不发 `/effort` 时仍覆写乐观 effort、Codex 未知 effort 时误选 `nextEfforts[0]`（`low`）；后端 `live_transcript_reader` 受限于 `usage.rs` 窄正则导致 `*-codex`/`o3` 及仅含 `effort` 的 `turn_context` 丢失运行时强度。 | Rust: `features/history/live_transcript_reader.rs`（必要时审慎评估 `usage.rs`）<br>TS: `apps/web-tap/src/useSessionModels.ts`, `cliAdapters/{claude,codex}.ts` |
| 5 | **P1** | Claude & Codex | `message_content.rs` 剥离了 Claude `tool_result.is_error`（导致失败编辑被渲染为成功并计入 Diff）以及全部 `event_msg`（丢失 Codex `event_msg.turn_aborted`）。 | Rust: `features/history/message_content.rs`, `live_transcript_projection.rs`<br>TS: `apps/web-tap/src/protocol.ts`, `tools.ts` |
| 6 | **P1** | Claude & Codex | `is_injected_prompt_content` 使用非锚定 `.contains(...)`，把包含 `<environment_context>` 等字面的真实用户提问误标为系统注入并丢弃。 | Rust: `features/history/message_content.rs`（锚定消息起始/独立 XML 包裹边界） |
| 7 | **P1** | Claude & Codex | `hooks/client.rs` 共享命令列表误抑制 LLM 命令 `/compact`、`/init`，漏抑制本地命令（Claude `/effort`/`/exit`/`/quit`；Codex `/new`/`/diff`/`/reasoning`/`/approvals`/`/exit`/`/quit`）。 | Rust: `features/hooks/client.rs`（按来源拆分抑制表） |
| 8 | **P2** | Claude | `parse_task_notification` 要求无属性单块前缀且遇到嵌套 `</result>` 或批量通知时返回 `None`，导致原始 XML 泄漏为用户气泡。 | Rust: `features/history/live_transcript_projection.rs`（支持属性、多块循环与块内 `rfind("</result>")`） |
| 9 | **P2** | Codex & Claude | `web_conversation.rs` 仅处理旧版两个 Codex 审批方法（新方法返回 `-32601` 导致回合中止），且未像 Codex 一样清理 Claude 冲突 `launch_args`。 | Rust: `commands/web_conversation.rs`（兼容 `execCommandApproval`/`applyPatchApproval`/`item/tool/requestUserInput` 及清理 Claude 冲突参数） |
| 10 | **P2** | Claude & Codex | `/model` 与 `/effort` 复用自由文本 bracketed paste + 固定 120ms 延迟，可能与 TUI 未发草稿拼接或在慢速 WSL/远端下丢失回车且无超时回滚。 | TS: `apps/web-tap/src/Terminal.tsx`（独立控制命令发送接口）、`terminalWrites.ts`（按需）、`SessionView.tsx`、`useSessionModels.ts`（确认超时与错误提示） |

### 3.1 契约与分工对齐
- **Rust 侧（`src-tauri/**`）**与 **TypeScript 侧（`src/**`, `apps/web-tap/**`）**按 IPC 字段 1:1 对齐：`history_read_live_transcript`（会话配置根与 WSL 分发版）、`agent_model_catalog_read`（provider/settings/profile/launch_args/cwd 及每模型 `defaultEffort`）、`TranscriptPart.isError`、`WorkspaceTerminal.source`。
- **刻意保留的契约**：`src-tauri/src/features/hooks/codex_goal.rs` 在缺失/不可读数据库时返回 `Unknown -> Running` 属于 `.trellis/spec/backend/codex-goal-hook-contracts.md` 明确契约，不做改动。
