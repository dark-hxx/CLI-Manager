# PRD: Web-Tap 终端关闭/重排闪烁修复、Claude Code & Codex 图标升级与跨层 CLI 集成修复

- **目标版本**：`V1.5.4`
- **工作分支**：`feat/tap-warm-ui-redesign`（基线 `master`）

## 背景与目标

本批次面向 `V1.5.4` 解决三类已定位并确认根因的问题，覆盖 `apps/web-tap`、桌面端 `src/` 与 Rust 后端 `src-tauri/`：

1. **Issue #1：Web-Tap 终端关闭残留与「文本重排 ↔ 原生画面」高频闪烁**
   - 终端在桌面端或 Web-Tap 关闭后，Web-Tap 页面卡在失联会话（`cli · 已结束` / `会话已结束`）而非退出至其他已挂载会话或 Launchpad，且桌面端 `terminalBridges` 未随会话移除释放。
   - 当会话为桌面持有尺寸控制权（`!webOwned`）且终端列宽落在 `.is-mirrored` 边距/滚动条差值区间时，`reading` 状态切换反过来改变容器布局并反复触发 `ResizeObserver`，导致「文本重排」与「原生画面」60fps 抖动（关闭与运行中切换「跟随桌面」均可能触发）。
   - 目标：在工作区对账边界与终端布局边界完成根因修复，保证关闭即干净退出、打开的已结束标签页保留真实上下文且零闪烁。

2. **Issue #2：`apps/web-tap` Claude Code 与 Codex 品牌图标及像素伙伴升级**
   - `AgentMascot.tsx` 当前使用的蟹/猫精灵非官方形象；`AgentIcon.tsx` 复用 `CliToolIcon` 的通用 Claude 星芒与 OpenAI 结图标，与 Claude Code / Codex 品牌及暖色工作台不统一。
   - 目标：仅在 `apps/web-tap` 内将像素伙伴升级为官方 **Clawd** 与 **Codex Blossom-Prompt** 像素伙伴，并在 `AgentIcon.tsx` 中为 `claude-code` / `codex` 提供无白框内联 SVG 标志，明暗双主题清晰可辨。

3. **Issue #3：Claude Code 与 Codex 跨层集成缺陷修复（10 项 P0/P1/P2）**
   - **P0（核心链路不可用）**：
     - `#1` WSL 实时对话记录与自定义配置目录（`CLAUDE_CONFIG_DIR` / `CODEX_HOME` / `cli_config_root`）匹配失败，且 `useWebDeviceBridge` 拒绝 WSL 路径。
     - `#2` `codex` 窄匹配及 `WorkspaceTerminal` 缺失 `session.cliTool` 导致实时会话降级为 `genericAdapter`（丧失对话/技能/模型切换，停止按钮发送 `Ctrl+C` 直接杀掉 CLI）。
   - **P1（关键正确性与协议缺陷）**：
     - `#3` 模型目录忽略提供商覆盖（`providerSnapshot` / `--settings` / `--profile` / `launch_args`）、`ANTHROPIC_MODEL`、项目级配置与 Codex `visibility`，且把 `=none` 的空 `efforts: []` 误回退为默认推理强度列表。
     - `#4` 切换模型时 Claude 乐观推理强度失真、Codex 未知强度静默降级为 `low`、以及非 `gpt-X.Y` 模型（`gpt-5.3-codex`、`o3` 等）与仅含 `effort` 的 `turn_context` 运行时强度被剥离。
     - `#5` Claude `tool_result` 的 `is_error: true` 被静默渲染为成功并计入 Diff 统计；Codex `event_msg.turn_aborted` 中断事件被丢弃。
     - `#6` `is_injected_prompt_content` 非锚定子串匹配误删提及 `<environment_context>` 等标签的真实用户消息。
     - `#7` `hooks/client.rs` 共享抑制列表误抑制需调用 LLM 的 `/compact` 与 `/init`，同时漏抑制本地命令（Claude `/effort`、`/exit`、`/quit`；Codex `/new`、`/diff`、`/reasoning`、`/approvals`、`/exit`、`/quit`）导致卡在 `running`。
   - **P2（重要边界与协议缺口）**：
     - `#8` `parse_task_notification` 无法解析带属性、嵌套 `</result>` 或批量多个 `<task-notification>` 块，导致原始 XML 泄漏为用户气泡。
     - `#9` `web_conversation.rs` 缺少较新 Codex `app-server` 审批/输入方法处理，且未对 Claude `launch_args` 冲突参数做清理。
     - `#10` `/model` 与 `/effort` 通过 bracketed paste + 固定 120ms 延迟发送，存在草稿拼接冲突与确认超时竞态。

## 明确范围边界

- **图标改动隔离**：Issue #2 仅修改 `apps/web-tap/`，不改动桌面端共享 `src/shared/ui/CliToolIcon.tsx`。
- **不违背既有契约**：`codex_goal.rs` 在缺失/不可读目标库时返回 `Unknown -> Running` 符合 `.trellis/spec/backend/codex-goal-hook-contracts.md`，不作为缺陷修改。
- **架构与质量约束**：单文件不得超过 2000 物理行；`apps/web-tap` 严禁导入 `apps/web` UI/状态；所有新增或调整的用户可见文案同步覆盖 `zh-CN` 与 `en-US`。
- **交付记录**：所有代码验证通过后，统一更新 `CHANGELOG.md`（写入 `V1.5.4`）、`docs/功能清单.md` 以及本任务的 `verification.md` 与 `task.json`。

## 4. 追加批次：Web-Tap 对话体验与完整性升级（2026-12-03）

1. **取消回答内容截断**：移除 `live_transcript_projection.rs` 与 `webTerminalTranscript.ts` 对消息正文的 4000 字符截断并去重 `parts` 文本标记，修正 `live_transcript_reader.rs` 与 `webTerminalTranscript.ts` 单条超页消息保底逻辑，并将 `MAX_WEB_RESULT_BYTES`（3 MiB）与 `MAX_SOCKET_FRAME_BYTES`（4 MiB）同步提升。
2. **修复中文标点邻接 Markdown 格式化**：新增 `apps/web-tap/src/markdown.ts`（`remarkCjkEmphasis`），结合 `remarkGfm`（`singleTilde: false`）解决中文标点/行内代码邻接粗体、斜体与删除线失效或跨段错配，并支持思考内容 Markdown 渲染。
3. **执行过程中默认展开、完成后自动收起**：执行期间自动展开外层过程卡片以紧凑单行展示 `思考 / 摘要` 与运行步骤（细节按需点开），回合结束后自动折叠；历史回合默认收起，尊重执行期间手动折叠与搜索命中临时展开。
4. **聊天化对话布局与 Agent 头像**：使用 `AgentIcon` 作为左侧头像（执行中带品牌光晕）并搭配独立 `.tap-agent-bubble` 回答气泡卡片，与右侧用户提问气泡形成左右对称聊天气泡布局。

## 5. 第二、三追加批次：交互体验打磨、Recap 展示与完成态发送钮对账（2026-12-03）

1. **左侧悬停拖拽调整对话栏宽度**：在居中对话栏左侧增加悬停显隐渐变细线拖把，支持帧节流对称缩放（`600–1440px`，默认 `840px`）、双击重置与键盘调节并持久化偏好。
2. **模型选择器优化与回显修复**：Rust 实时读取解析 Claude `<command-name>/model</command-name>` + `<command-args>` 与 `<local-command-stdout>` 并经 `runtimeModel` 下发；前端归一化匹配后缀与 `[1m]` 标签、展示当前模型摘要横幅、按模型家族分组与紧凑通道徽章，并在打开浮层时自动滚入视图。
3. **Claude `※ recap` 总结卡片**：从实时 JSONL 读取 `system/away_summary` 投影为 `role: "system"` / `kind: "recap"`，挂载到 `Turn.recaps` 并在回答脚注下方以 `.tap-recap` 提示卡呈现。
4. **完成态发送按钮卡死根因修复**：修正 `resolveDaemonAttachTaskStatus` 对缺失 `taskStatus` 存活 daemon 终端误标 `"running"` 的问题，并在 `live_transcript_reader.rs` + `SessionView.tsx` / `Conversation.tsx` 建立转录权威 `turnState` / `turnSettledSeq` 对账，避免钩子延迟或漏收 `Stop` 时发送钮与模型选择器卡死在停止态。
