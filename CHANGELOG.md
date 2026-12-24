# Changelog

## [TEMP] - 2026-12-14

### 实时统计 / 上下文构成

- 实时统计面板新增“上下文构成”卡片，显示当前会话最近一次请求的上下文被系统提示、工具定义、MCP 工具、Skills、记忆与规则、文件内容、工具结果和对话消息各占用多少。点击分类可查看具体的 MCP 服务器、文件或工具。字号、间距和构成条与其他统计卡片一致。
- 总量取自会话记录的实际用量，各分类为估算；会话缺少工具定义记录时，推算部分以斜纹标出。卡片只读取数量和名称，不返回也不保存提示词正文。
- 卡片可在侧边栏设置中隐藏和排序，已有排序会把它放在“模型与上下文”之后。支持本机与 WSL 的 Claude Code、Codex、Pi、Grok、OpenCode 和 Antigravity 会话，其他 CLI 和 SSH 会话显示暂不支持。
- Grok、OpenCode 和 Antigravity 的会话不记录工具定义，这部分始终以推算显示；Pi 的 MCP 工具在会话中没有服务器标记，计入“工具定义”。

### 终端 / 全屏选区复制

- 修复桌面全屏 TUI 中本地拖选回复后，界面重绘导致复制出输入区横线等新内容的问题。快捷键、右键和原生复制使用松开鼠标时选中的文字；已有本地选区时，右键复制不再先把点击发给 TUI。未改变由 Claude Code 等应用自行处理的拖选与自动复制。

### 界面 / 精致图标

- 终端工具侧栏图标从 18px 缩小至 16px，按钮点击区域和间距不变。
- 首页、窗口与布局操作、终端工具栏和设置页改用 V7 彩色纯符号，去掉图标底板、渐变和高光。颜色适配应用、终端及侧栏皮肤的明暗，保留状态色。
- 沿用“精致图标”开关；经典模式、项目树图标、品牌和自定义标识保持原样。

## [V1.5.5] - 2026-12-12

### Tap / Web 终端

- 修复桌面窗口最小化或隐藏到托盘后，远程输入明显变慢、连续发送时偶尔只粘贴却不提交的问题（[#302](https://github.com/dark-hxx/CLI-Manager/issues/302)）。桌面端收到命令即唤醒处理，并在后台及时转发终端回显。

### Oh My Pi 与终端显示

- 新增 Oh My Pi（`omp`）工具及独立历史来源，可浏览、搜索默认目录中的会话并按 ID 恢复（[#251](https://github.com/dark-hxx/CLI-Manager/issues/251)）。
- 显式启动 OMP 的终端保留原始颜色和提示输出，不再套用 Pi 的输出过滤和通用 TUI 背景重绘（[#264](https://github.com/dark-hxx/CLI-Manager/issues/264)）。

### SSH 主机与文件传输

- 双栏文件浏览器支持右键复制路径、打开目录、添加上传、下载及确认删除远程条目；SSH 主机设置新增临时本地端口转发及停止操作（[#226](https://github.com/dark-hxx/CLI-Manager/issues/226)）。

### 历史会话

- 宽屏下左侧切换项目、中间查看及恢复、右侧筛选会话，窄屏保留项目下拉。切换目录时清除旧详情和搜索命中，底部可填写标题并在选中目录新建会话（[#266](https://github.com/dark-hxx/CLI-Manager/issues/266)）。

## [TEMP] - 2026-12-05

### 对话上下文过滤

- 修复不带目录的 `AGENTS.md instructions` 标题泄漏到对话的问题；优先按 Codex `content_item_kinds` 来源元数据分类，旧快照与 AI 进展复用 `promptContext.ts` 拆分完整前置包装并保留混合真实正文，升级派生解析版本。

### Tap Web 终端控制与会话身份

- 修复 Tap `controlCommand` 在桌面 WebView2 后台限频批处理下未提交或串联的问题：拆分为单字节清行（`\x15`、`\x0b`）+ bracketed paste + 末尾 `\r`，桌面桥接在控制/粘贴边界间隔 `50ms`。
- 独立 Web Codex 会话（`web_conversation.rs`）初始化 `app-server` 时保持 `clientInfo.name = "codex-tui"` 官方身份，确保对外请求 `originator` 与 `User-Agent` 维持 `Codex`。

### 实时统计侧边栏

- 修复「工具与扩展」显示两个 MCP 分组的问题。同一服务只展示一行，实际调用次数与推断次数分别显示；只有推断记录时也能看到明细。

## [V1.5.4] - 2026-12-04

### 桌面文件浏览器

- 文件列表底部固定留出根目录右键区域。列表填满或滚动到中途时，也能直接新建文件、文件夹或粘贴到项目根目录。
- 缩小文件树在切换选中项、展开目录和编辑文件时的重绘范围，减少长列表操作时的卡顿。

### Tap Web 终端关闭同步与重排闪烁修复

- **会话关闭权威对账与桌面桥接清理（`apps/web-tap/src/useWorkspace.ts`、`src/features/terminal/hooks/useWebDeviceBridge.ts`）**：
  - `useWorkspace.ts` 新增权威 `applyWorkspace` 对账逻辑（统一覆盖 `refresh()` 与 WS `workspace.updated`，维护 `workspaceUpdatedAt`、`pendingCloses` 与 10s TTL `pendingStarts` 并在切换设备/过期/重新扫码时清空）：会话在桌面端或 Web-Tap 关闭后自动 `detach`、清理输出流与状态，优先切换至最近存活的已挂载会话或退回 Launchpad，同时清理 `localStorage` 选中项并重置 URL 为 `/tap/`；`end(id)` 立即乐观移除并阻止过期快照复活（WS `ready` 时补发未完成 `close`），而在**仍打开的桌面标签页**内进程自然退出时继续保留上下文不误驱逐。
  - 桌面端 `useWebDeviceBridge.ts` 在 `unsubscribeTerminals` 中同步销毁并移除已关闭会话对应的 `terminalBridges` 与 `terminalOutputSequences`，消除本地关闭标签页后的桥接残留。
- **消除「文本重排 ↔ 原生画面」高频闪烁（`apps/web-tap/src/Terminal.tsx`、`apps/web-tap/src/session.css`）**：
  - 将 `.is-mirrored` 严格绑定至 `!webOwned`、新增仅改变背景绘制的 `.is-reading`（与 `.tap-terminal-reader` 共享 `var(--term-bg)`，零 padding/尺寸/滚动条变化），打破切换 `reading` 触发 `ResizeObserver` 的 60fps 振荡环；为 `narrow` 判定增加 2 列滞回（`usingReader ? term.cols > fitCols : term.cols > fitCols + 2`），并在终端未连接（`!connected`）时禁用尺寸控制权切换与 `claimSizeOwner` 调用。

### Tap Web 对话完整展示、Markdown 修复与聊天化布局

- **消除回答截断（`live_transcript_projection.rs`、`live_transcript_reader.rs`、`webTerminalTranscript.ts`、`webManagement.ts`、`apps/server/src/ws.rs`）**：
  - 取消 `project()` 与 `terminalTranscriptPage()` 对消息正文 `message.text` 的 `4000` 字符截断并置 `truncated: false`，将 `kind: "text"` 位置标记项 `text` 置空以避免正文翻倍序列化；工具调用/结果/思考块仍保持单块有界。
  - `live_transcript_reader.rs` 与 `webTerminalTranscript.ts` 为 `CACHE_BYTES` 淘汰与 `PAGE_BYTES` 分页补充单条超大消息保底逻辑（`ring.len() > 1` / `!messages.is_empty()`），并将 `MAX_WEB_RESULT_BYTES` 提升至 `3 MiB`、`MAX_SOCKET_FRAME_BYTES` 提升至 `4 MiB`，确保超长 Markdown 回答不断行不丢字且翻页不卡死。
- **修复中文标点邻接 Markdown 渲染（`apps/web-tap/src/markdown.ts`、`Conversation.tsx`、`session.css`）**：
  - 新增零外部依赖 remark AST 插件 `remarkCjkEmphasis`（配合 `remarkGfm` `singleTilde: false`），修复 `**...。**其中`、`中文**“引号”**中文`、`这是**\`code\`**后面`、`~~旧。~~新`、`***重点！***继续` 等在 CommonMark 严格边界规则下未被解析或跨段错配的问题，并保留反斜杠转义、HTML 实体、行内代码、数学公式与通配符字面量语义。
- **执行过程自动展开、回答到达自动收起（`Conversation.tsx`、`ConversationActivity.tsx`）**：
  - `TurnView` 与 `ConversationActivity` 新增自动/手动折叠状态机：执行中自动展开过程卡片与思考（`reasoning` 以 Markdown 渲染），工具单步维持单行摘要按需点开，暂态空闲不闪烁收起，尊重执行期间手动折叠；当 LLM 最终回答到达时自动收起过程与思考，已完成的独立历史回合默认保持折叠。
- **左右对称聊天化布局与 Agent 头像（`Conversation.tsx`、`session.css`、`chat.css`、`AgentIcon.tsx`）**：
  - 对话区升级为聊天风格：右侧保持暖色用户气泡（`16px 16px 4px 16px`），左侧新增 `.tap-agent-row`，使用新设计的 `AgentIcon`（Claude Code Clawd / Codex 花瓣 / 通用终端回退）作为左侧 `.tap-agent-avatar` 头像（运行中附带陶土橙光晕），配合显示名称、有界执行过程卡与 `.tap-agent-bubble` 回答气泡（`4px 16px 16px 16px`），并同步更新 `apps/web-tap/DESIGN.md`。

### Tap Web 对话栏宽度拖拽、模型选择器升级、会话 Recap 与发送态对账

- **左侧悬停拖拽调整对话栏宽度（`preferences.ts`、`SessionView.tsx`、`Conversation.tsx`、`session.css`、`i18n.ts`）**：
  - 桌面端在居中对话栏左边缘新增默认隐形、悬停显隐的柔和渐变细线拖把（`.tap-chat-resize-handle` / `.tap-chat-resize-bar`）：拖动过程使用 `requestAnimationFrame` 流畅预览对称列宽（`600–1440px`，默认 `840px`，联动搜索栏、消息流与底部输入栏），松手或双击重置（`840px`）后再持久化至 `preferences.chatWidth`；支持方向键（`ArrowLeft` / `ArrowRight` / `Home`）无障碍调节，移动端/触屏（`<= 767px` / `pointer: coarse`）自动隐藏。
- **模型选择器结构重构与 `/model` 自动回显（`live_transcript_reader.rs`、`modelPicker.ts`、`useSessionModels.ts`、`ModelControls.tsx`、`Conversation.tsx`、`session.css`）**：
  - Rust `live_transcript_reader.rs` 解析 `<command-name>/model</command-name>` + `<command-args>` 与 `<local-command-stdout>`（兼容带反引号 `` `model · tag` ``、`[1m]` 上下文后缀及 `Set model to ...` / `Kept model as ...` / `Set effort ...`），优先还原含供应商前缀的完整目录 ID 并经 `TranscriptPage.runtimeModel` 回传前端（向后翻页不丢失）；`modelPicker.ts` 归一化上下文后缀与大小写并支持唯一斜杠后缀匹配。
  - 重构 `ModelControls.tsx` 浮层：顶部新增当前生效模型摘要横幅（`.tap-model-current`，自定义/未收录模型亦可直观展示）、按模型家族分段（超过 6 项且跨家族时显示 `Claude` / `GPT / Codex` / `DeepSeek` / `Gemini` / `Qwen` / `GLM` / `Kimi` / 其他）、独立提供商/通道标签徽章（`.tap-model-tag`，清理重复 `via ...` 文本）、搜索清除钮与打开时自动滚动高亮至 `[aria-selected="true"]`。
- **执行过程紧凑实时展开、Claude Recap 总结卡片与完成态发送钮对账（`live_transcript_projection.rs`、`live_transcript_reader.rs`、`terminalStatus.ts`、`turns.ts`、`Conversation.tsx`、`SessionView.tsx`、`chat.css`）**：
  - 执行过程 `.tap-fold-card` 在本轮执行中自动展开外层步骤流（呈紧凑单行 `思考 / 摘要` 与 `运行 · ...` 行），回合结束自动收起，单步推理与命令细节保持按需点开。
  - Rust 实时读取解析 Claude Code `type: "system"` / `subtype: "away_summary"`（清理尾部 `(turn off recaps in /config)` 提示）并经 `role: "system"` / `kind: "recap"` 投影至 `Turn.recaps`，在回答脚注下方渲染带 `※` 标识与 24 小时时间戳的暖色微提示卡（`.tap-recap`），支持对话搜索高亮且不覆盖正式回答。
  - 根因修复完成后红框停止按钮卡死：桌面端 `resolveDaemonAttachTaskStatus` 不再将缺省 `taskStatus` 的存活 daemon 终端伪造为 `"running"`（改为 `"none"`）；Rust `Reader` 基于 `system/turn_duration`、`stop_hook_summary`（排除 `preventedContinuation: true`）、`away_summary`、`task_started` / `task_complete` / `turn_aborted` 维护权威 `turnState` / `turnSettledSeq`（通过 `state_version` 失效 `revision`）；`SessionView.tsx` 与 `Conversation.tsx` 在转录已落定 `idle` 时即时解除陈旧 `activity === "running"`，恢复发送按钮与模型切换控制。

### Tap Web Claude Code 与 Codex 品牌图标及像素伙伴升级

- **仅限 `apps/web-tap` 范围的品牌图标与像素伙伴焕新（桌面端 `src/shared/ui/CliToolIcon.tsx` 保持不变）**：
  - `AgentMascot.tsx` 将 `claude` 替换为官方 Claude Code **Clawd** 像素形象（`#d97757` 身体与四足齐平 `y=20`、`#1c1410` 高对比双眼），将 `codex` 替换为源自官方 `codex-2` 的对称六瓣 **Blossom-Prompt** 像素伙伴（`#9e95ff → #687eff → #4b5aff` 渐变 + 居中白色 `>_` 提示符 + 齐平双足），并将休眠 `.tap-mascot-sleep` `zZ` 上移 1px 避免与 Clawd 右上角重叠。
  - `AgentIcon.tsx` 为 `claude-code` 与 `codex` 提供无白框内联 `24×24` SVG（`CodexMark` 通过 `useId()` 隔离 `<linearGradient>` ID，`aria-hidden="true"`、`focusable="false"`），其余 CLI 继续沿用既有 `CliToolIcon` / `TerminalSquare` 回退；同步更新 `apps/web-tap/DESIGN.md` 与 `agentMascot.test.mjs`。

### Claude Code 与 Codex 跨层集成修复

- **WSL 实时对话记录、自定义配置目录与跨边界路径匹配（P0）**：
  - `history_read_live_transcript`（`live_transcript.rs`、`live_transcript_reader.rs`）新增可选 `wslDistroName` 与 `resolve_live_config_dir`（将 POSIX / `~` / 默认 WSL `~/.claude`、`~/.codex` 映射至 WSL UNC 路径），并以 `cwd_matches_live_project` 替换简单字符串相等以准确匹配 Windows 盘符 ↔ `/mnt/<drive>` 及 WSL UNC ↔ Linux 项目根路径；桌面端 `webManagement.ts` 透传会话级 `CLAUDE_CONFIG_DIR` / `CODEX_HOME` / `project.cli_config_root` 与 `wslDistroName` 并在 I/O 后重校验，`useWebDeviceBridge.ts` 改用 WSL 感知 `pathsMatchLocalOrWsl`。
- **Codex 宽边界识别与 `WorkspaceTerminal.cliTool` 透传（P0）**：
  - 放宽 `providerSwitching.ts` `getProviderSwitchAppType` 对 Codex 可执行名与命令变体（`codex.cmd`、`codex.exe`、完整路径、`wsl codex`、`codex --...`）的匹配；`crates/web-protocol`（`WorkspaceTerminalSummary.cli_tool`）与 `apps/server`（`ws.rs` 校验 `<= 64` 字节且无控制字符）新增可选 `cliTool` 字段；桌面桥接 5 处入口（`useWebDeviceBridge.ts`、`webManagement.ts`、`webTerminalModels.ts`、`webTerminalSkills.ts`）统一归一化为规范 `"claude" | "codex"`（保留显式非支持工具如 `"shell"` 不误回退）；Tap `SessionView.tsx`、`Sidebar.tsx`、`Inspector.tsx` 与 `cliAdapters/` 优先按 `session.cliTool ?? project.source` 解析适配器，避免退化为 `genericAdapter` 丢失对话/技能/模型能力及误发 `Ctrl+C`（`\x03`）杀进程。
- **模型目录分层、提供商覆盖与推理强度状态修正（P1）**：
  - `agent_model_catalog_read`（`model_catalog.rs`）与 `webTerminalModels.ts` 透传 `session.providerSnapshot`（`claudeSettingsPath`、`codexProfileName`、`codexConfigOverrides`，含异步后上下文变更守卫）、按 Agent 隔离的 `launch_args`（防止 Claude 布尔 `-c`/`-p` 吞掉后续 `--model`/`--settings`）及项目级 `.claude/settings{.local,}.json` / `.codex/config.toml`；Claude 支持读取 `env.ANTHROPIC_MODEL` 并在无 `modelPicker` 时解析别名，Codex 支持 `[profiles.<name>]`、`-c` 覆盖、`visibility: "hide"` 过滤（保留当前模型）与每模型 `defaultEffort`；全链路保留显式空数组 `efforts: []`，避免 `=none` 模型被误回退为默认推理强度。
  - 修复模型切换乐观状态与非 `gpt-X.Y` 模型运行时强度追踪：`cliAdapters/` 新增 `modelSwitchSetsEffort`，Claude 切模型不再虚构乐观 effort，Codex 未知 effort 优先使用 `defaultEffort` 或省略而不再静默降级为 `"low"`；Rust `live_transcript_reader.rs` 与 `scanner.rs` 支持追踪 `*-codex`、`o3` 等模型及仅含 `effort` 的 `turn_context`（保持 `usage.rs` 统计口径不变）。
- **工具失败态、Codex 中断事件、注入内容锚定与任务通知解析（P1 / P2）**：
  - `message_content.rs` → `TranscriptPart.isError` → `apps/web-tap/src/tools.ts` 全链路透传 Claude `tool_result.is_error`，准确标记失败步骤并将失败编辑排除出 `turnChanges` Diff 统计；新增 Codex `event_msg.turn_aborted` 解析并与相邻 `response_item` `<turn_aborted>` 去重。
  - 锚定 `is_injected_prompt_content` 至消息起始/独立 XML 包裹边界，避免提及 `<environment_context>`、`### Available Skills` 等字面的真实用户提问被误判为系统注入并丢弃；升级 `parse_task_notifications` 支持 `<task-notification ...>` 属性、嵌套 `</result>`（`rfind`）、批量多块通知及 `failed`/`error` 失败态透传。
- **Hook 分来源命令抑制、会话协议加固与控制命令隔离（P1 / P2）**：
  - `src-tauri/src/features/hooks/client.rs` 按 `claude` / `codex` 拆分本地命令抑制表：移出需调用 LLM 的 `/compact` 与 `/init`，补齐本地命令抑制（Claude `/effort`、`/exit`、`/quit`；Codex `/new`、`/diff`、`/reasoning`、`/approvals`、`/ps`、`/personality`、`/exit`、`/quit`），避免触发无 `Stop` 的假 `running` 卡死。
  - `src-tauri/src/commands/web_conversation.rs` 新增 `claude_launcher_args` 拒绝越权审批参数并清理冲突 `--print`/`--output-format`/`--resume` 参数；新增 `codex_approval_response` 兼容 v2 与 v1（`execCommandApproval`、`applyPatchApproval`）审批请求，并对 `item/tool/requestUserInput` 返回明确 `cli_user_input_unsupported`。
  - `Terminal.tsx` 新增 `TerminalHandle.controlCommand` 用于 `/model` 与 `/effort` 派发：校验单行斜杠命令、先发送 `\x15\x0b`（Ctrl+U + Ctrl+K）清理未发草稿再直写提交并做断连代际保护；`useSessionModels.ts`、`ModelControls.tsx` 与 `i18n.ts` 新增 10 秒确认超时回滚及中英文（`zh-CN` / `en-US`）失败/未确认提示。

### Tap Web 工作台暖炭黑视觉与交互重塑

- **暖炭黑深色 / 晴白浅色 + 陶土橙配色体系（单会话 `apps/web-tap` 范围）**：
  - 将 `styles.css`、`panels.css`、`turnRail.css`、`completion.css`、`chat.css`、`session.css`、`Terminal.tsx`、`ansi.ts`、`preferences.ts` 与 `index.html` 全面切换为 Warm Obsidian Dark（保持 `#121110` 画布、`#191816` 表面、`#22201d` 浮层、`#151412` 终端、`#d47451` 陶土光标与 `#121110` `theme-color`）与提亮后的晴白浅色模式（`#ffffff` 画布与浮层卡、`#fbfaf8` 侧栏表面、`#f4f2ef` 柔灰、`#ece9e4` 边框、`#fff6f2` 用户提问气泡、`#fffbeb` 暖琥珀提示、`oklch(.58 .16 36)` 晴朗陶土橙与 `#ffffff` `theme-color`），清零旧冷紫（`280`/`283`/`285`/`#a78bfa`/`#c4b5fd`/`#1c1b22`/`#0e0e13`）硬编码值。
  - 优化桌面与手机端顶栏（`SessionHeader.tsx` 清晰双行手机标题与等宽副标题、带 `1px` 边框与浮层滑块的 `[对话 | 终端]` 分段切换、陶土橙运行态圆点）、右侧栏/设置/快速启动器、TurnRail 跳点与补全浮层。
- **左侧会话栏沉静化与树形对齐精修（`panels.css`、`Sidebar.tsx`）**：
  - 将 `.tap-nav-row-wrap.is-current` / `.tap-folder-row.is-current` 选中态由红褐色背景改回中性浮层（深色 `#22201d` `--surface-elevated` + `1px` `--border` 内描边，浅色 `#f1efec`）配 2px 陶土橙左侧竖条（`.tap-open-mark`）；`.tap-cli-tag` 与 `.tap-count` 改用中性沉静灰阶，统一 `.tap-folder-caret` / `.tap-folder-indent` 宽度至 `18px`、行高 `34px`、柔和分组图标与 `.tap-folder-items` 树形引导线，并为 `.tap-search` 提供 `1px` 边框与 `--bg` 底色（浅色 `#ffffff`、深色 `#121110`）。
- **对话像素伙伴装饰（`AgentMascot.tsx`、`Composer.tsx`、`SessionView.tsx`、`Settings.tsx`、`preferences.ts`、`session.css`）**：
  - 新增 `AgentMascot` 在对话视图顶部边框蹲坐对应当前 CLI 的 `24x20` 像素小角色：`claude`/`claude-code`（陶土橙像素小蟹）、`codex`（薰衣草蓝猫）、`gemini`/`agy`（金蜜靛蓝蜂）、`kimi`（薄荷绿兔）与默认 `cli`（终端 `>_` 机器人），随会话状态呈现 `idle`（呼吸）、`working`（跳动与像素火花）或 `sleeping`（半透明配像素 `zZ`）；点击触发 450ms 轻跳 (`is-booped`) 且 `onPointerDown` 阻止抢夺输入框焦点，支持 `prefers-reduced-motion`。
  - 当存在 `TaskDrawer` 时自动切换停靠于任务抽屉上方（`.tap-dock-mascot`），无任务卡时停靠于输入栏右上缘（`.tap-composer-mascot`）并在打开补全浮层或显示内联提示横幅时自动隐藏；增加底部安全间距避免遮挡末条消息或跳回最新按钮，可在「设置 → 显示 → 对话角色装饰」（`mascot`）中一键开关并持久化保存。
- **DSH 风格无框执行过程流与步骤排版（`Conversation.tsx`、`ConversationStep.tsx`、`ConversationActivity.tsx`、`chat.css`、`tools.ts`）**：
  - `tools.ts` 新增 `turnStepBreakdown` 统计步骤数与失败/编辑/运行/读取/搜索分类；`.tap-fold-card` 去除外框盒改用扁平排版折叠头与底部分隔细线，按状态显示 `workingSteps` / `completedIn` / `completedSteps` + 内联 `ChevronDown`、右侧柔和珊瑚红圆点失败胶囊（`• {n} 个失败`）、模型与 `+N −M`，并继续严格保持执行过程与步骤详情默认收起（`expanded === false`）。
  - 展开 `.tap-process` 时顶部展示行动摘要句（`stepSummaryRead` / `stepSummaryEdit` / `stepSummaryRun` / `stepSummarySearch` / `stepSummaryTool`），下方所有步骤与命令按 `[14px 图标] 动词 · 摘要` 垂直左对齐平铺（隐藏常规左侧折叠箭直至悬停/聚焦/展开，`.tap-step-exit` 使用柔和珊瑚红圆点胶囊，`.tap-activity.is-reasoning` 保留左侧细竖线），`.tap-chat-find-open` 调整为圆形悬浮搜索钮。
- **真实数据任务清单抽屉与终端任务徽章**：
  - `tools.ts` 新增 `latestSessionTodos` 从真实对话记录的 `TodoWrite`/`update_plan` 工具调用推导当前任务进展（无记录时不渲染、不伪造数据）；新增 `TaskDrawer.tsx`（`.tap-task-card` 可折叠任务抽屉 + `--brand` 进度条，以及终端视图右上角 `TerminalTaskPill` 紧凑胶囊），经由 `SessionView.tsx` 与 `Terminal.tsx`（`taskPill`）联动，同时覆盖 `zh-CN` / `en-US` 双语并补充 `tools.test.mjs` 与 `taskDrawer.test.mjs`。
- **修复 `<task-notification>` 与本地命令 XML 误渲染、模型切换回弹及停止钮卡死**：
  - Rust（`src-tauri/src/features/history/live_transcript_projection.rs`）与 Tap（`apps/web-tap/src/turns.ts`）双端协同：将 `<task-notification>...</task-notification>` 后台子代理回传清洗剥离 XML 标签后投影为 `role: "tool"` / `toolName: "Agent"` 过程步骤（按 `<tool-use-id>` 配对），不再生成 `role: "user"` 气泡；将仅含 `<local-command-caveat>` / `<command-name>` / `<command-message>` / `<command-args>` / `<local-command-stdout>` / `<local-command-stderr>` 的本地斜杠命令包装块静默过滤（保留包含普通 `<` 字符的正常用户输入）。
  - 解除模型/强度切换卡死与回弹：`src-tauri/src/features/hooks/client.rs` 新增 `should_suppress_local_command_prompt` 在 `UserPromptSubmit` 阶段抑制 `/model`、`/effort`、`/status` 等 38 个本地非 LLM 命令（不触发无对应 `Stop` 的假 `running`）；`SessionView.tsx` 新增 `suppressedRunningCycle` 与 8s `localCommandGuardUntil`，点击中断立即解除停止钮与模型锁并在下次发送或新 `idle -> running` 周期重武装；`useSessionModels.ts` 修复目录刷新时乐观模型/强度被旧 `runtimeModel` 覆盖回弹的问题，直至新回复返回更新 `runtimeModel` 后自然接管。
- **界面与终端字体切换（`preferences.ts`、`styles.css`、`Settings.tsx`、`Terminal.tsx`、`session.css`）**：
  - 新增持久化的 `uiFont`（`system` / `sans` / `serif` / `mono`）与 `monoFont`（`system` / `tap` / `cascadia` / `jetbrains` / `fira`）预设，在 `Settings.tsx` 提供带实时字体预览的可换行单选胶囊，同步写入 `root.dataset.uiFont` / `root.dataset.monoFont` 与 `--sans` / `--mono` 变量，并在 `Terminal.tsx` 初始化及切换 `monoFont` 时通过 `resolveTerminalFontFamily` 动态更新 xterm `fontFamily` 并触发重排。
- **暖琥珀内联横幅、触控按键条与悬浮输入栏**：
  - `Composer.tsx` 的 `.tap-inline-error` 升级为 `--warning-surface` / `--warning-border` 暖琥珀提示卡，提供可选「查看终端」直达按钮与 `×` 关闭按钮（`dismissAlert`）；`KeyBar` 采用带微高光与底边阴影的立体键帽（`--keycap-bg` / `--keycap-border`，手机 `34px` / 桌面 `32px`，陶土橙回车与锁定态）；输入卡采用圆角浮层设计并将 `modelControls` 右对齐置于圆形陶土橙发送/停止按钮旁；手机端终端右上角芯片条改为不遮挡首行的顶部紧凑条。
  - `DockStatus` 与 `TerminalCompactBar` 严格只展示主机真实上报状态（连接、终端尺寸、项目/文件、Git 分支与 `+N −M`），不虚构配额或用量百分比。

### WebView2 崩溃与卡死恢复（#301）

- 修复系统虚拟内存（提交）耗尽等原因导致 WebView2 进程崩溃后，主窗口一直黑屏、点击无响应且无法关闭、只能强制结束进程的问题（2026-11-28 起）：后端直接监听 WebView2 `ProcessFailed`，浏览器进程退出时自动重启界面，主框架渲染进程退出时原地重载；重启前等待系统提交余量，余量不足或短时间内反复崩溃时改用原生对话框询问。终端会话运行在后台服务中不受影响，重启后提示原因。
- 渲染进程卡死（进程仍在、对输入持续无响应约 25–30 秒）时弹出原生对话框，可选择重启界面或继续等待；继续等待后 60 秒内不再重复询问。
- 界面卡死时托盘「退出」与关闭窗口不再失效：前端 5 秒内未应答退出/关闭请求即询问是否强制退出（Windows）。
- 托盘菜单新增「重新加载界面」，确认后重载主窗口；主窗口正处于无响应时直接重启界面。
- 前端失效期间不再向日志反复写入 `WebView2 error (0x8007139F)`，改为计数，避免挤掉崩溃现场证据；崩溃、恢复、卡死与手动重载均写入 `crash.log`。

### 侧边栏实时统计

- 修复 Codex 会话日志持续追加、文件修改时间暂未更新时，实时统计的会话时长停在几分钟的问题。时长随日志中的最后活动时间更新，本地实时统计和回放仍按摘要文件信息判断是否需要重新读取。

### Tap Web 工作台界面重整与终端尺寸自适应

- **终端宽度脱离桌面窗口（聚焦感知自动让权 + 手动一键切换 + 镜像居中画布）**：
  - 修复桌面端 CLI-Manager 被浏览器遮挡或后台失焦时仍持续锁定 PTY 尺寸导致网页端无法自适应宽度的根因：`useXTermController` 与 `terminalSizeOwnership` 新增窗口聚焦（`document.hasFocus()` + `focus`/`blur`/`visibilitychange`）感知，桌面窗口失焦/最小化/切离标签页 250ms 防抖后自动向 Web 释放 PTY 尺寸权（移动端默认保持「跟随桌面 / 文本重排」，不反向挤压桌面 PTY）；重新聚焦桌面窗口时立即收回桌面尺寸并恢复原生排版。
  - `crates/web-protocol`（`TerminalCommand::Resize` 新增向后兼容可选字段 `claim?: "web" | "desktop"`）与 `apps/server` 校验同步支持显式接管/归还尺寸声明，经典 Web 及旧版桌面端保持兼容。
  - Tap 终端右上角与底栏新增「适应网页 / 跟随桌面」快捷切换（设置页同步新增「终端宽度模式：自动 / 适应网页 / 跟随桌面」）；处于「跟随桌面」镜像态且未开启文本重排时，终端画布在深色舞台中居中并以细边线成框呈现，消除右侧大块留白。
- **左侧会话栏结构重构**：
  - 顶部新增置顶「运行中」会话区，直接展示实时运行会话，支持搜索同步过滤与一键切换，不再被淹没在多层项目树中。
  - 同目录配置多 CLI 的重名项目不再反复打印相同本地路径，改为右侧 CLI 徽标（`Claude` / `Codex` / `终端`）消歧（仅不同目录的重名项目保留路径区分）。
  - 消除同名唯一子会话嵌套套娃：单无 worktree 且与项目同名的会话直接点击项目行即可进入，不再额外展开一层同名子行；桌面端支持收起/展开侧栏，底部修复设备名称过短截断的问题。
- **顶栏、底栏与终端空间精简**：
  - 清理顶栏与底栏反复出现的冗余项目名及右侧面包屑，桌面端顶栏以状态点、标题、CLI/Worktree 徽标呈现，仅在连接异常/非运行态展示状态文案。
  - 桌面浏览器处于「终端」视图且无草稿时，底部大型输入卡默认收起为单行紧凑终端底栏（提供展开输入栏、中断、终端按键开关、尺寸模式、Git 分支与文件入口），把垂直可视空间还给终端；有未发送草稿或手动展开时随时切换完整输入卡。
- **对话模式秩序优化**：
  - 统一右侧搜索浮钮、TurnRail 跳转刻度与「回到最新」按钮的右缘对齐轴线，优化 Markdown 表格圆角边框、表头衬底与行分隔线间距；同步覆盖 `zh-CN` 与 `en-US` 双语及浅/深色主题。
  - 支持在网页 Tap 对话框与原生终端中直接粘贴剪贴板图片（自动上传，不干扰纯文本粘贴），并移除输入框底部冗余的 `输入 / 选择 Skill，@ 选择项目文件` 提示文案。
- **Claude Code v2.1+ 对话记录去重**：
  - 修复 Claude Code v2.1+ JSONL 写入 `api-request-blob` 及辅助元数据记录导致历史索引与实时对话（`live_transcript_reader`）重复输出同一条消息的根因：`parse_message` 统一跳过 `api-request`、`api-request-blob`、`api-request-shape`、`attachment`、`last-prompt`、`mode`、`permission-mode`、`atis-latch`、`tools-used`、`queue-operation`、`file-history-delta`、`cost-state`、`progress`、`custom-title`、`agent-name`、`pr-link`、`compact_boundary` 与 `microcompact_boundary` 根类型，保持 `user`、`assistant`、`response_item`、`file-history-snapshot` 及 Pi `message` 解析不受影响。
- **Web 附件缩略图安全读取通道（`terminal.read_attachment`）**：
  - 新增 `file_read_attachment_image` Tauri 命令与 `terminal.read_attachment` Web 能力/操作：严格校验单段安全图片文件名（拒绝 `/`、`\`、`..`、控制字符、超长名与非图片扩展名），通过既有附件目录查找与规范父目录/符号链接检查阻止路径越界（不隐式新建缺失目录），并将操作接入 `reads` 并发通道；旧主机未注册该能力或附件超过 2 天保留期清理后安全回退，不影响基础对话使用。
- **Antigravity (AGY) 风格 Tap 输入框与对话界面升级**：
  - **输入框附件体验（`Composer` / `SessionView`）**：粘贴或上传的图片在输入栏上方以 56×56 横向缩略图条呈现（不再把 `C:\...\attachments\...` 等原始主机路径插入文本框），支持即时本地预览（会话内 64 项 LRU 内存缓存 + `URL.createObjectURL`/`FileReader` 并在移除/发送/卸载时释放）、上传转圈状态、悬停/聚焦/触屏可及的 `×` 移除、点击缩略图灯箱预览、工具栏一键图片上传按钮，以及「仅发图」或「图文混发」（仅发送成功时清空草稿与待发附件并更新 `onPresence`）。
  - **AGY 对话呈现与实时反馈（`Conversation` / `ImageLightbox`）**：用户提问升级为带轻量化浮层底色与描边的 AGY 卡片（`zh-CN`/`en-US` 及浅/深双主题自适应），自动剥离已知宿主附件路径并展示可点击缩略图画廊（失败或无能力时回退为干净的文件名徽标，不泄露原始路径）、灯箱大图查看（固定遮罩 + `Escape`/点击遮罩/关闭按钮，遵循 Tap 弹层栈，不使用 `<dialog>.showModal()` 或 `inert`）与静默「复制提问」按钮；发送后立即在最新轮次下方（含首条消息尚未落盘时）展示实时「正在思考…」/当前活跃步骤摘要与转圈反馈，随回复到达或 15 秒空闲自动清除；「执行过程」重塑为结构化 AGY 折叠卡（状态图标/转圈、步骤计数、模型胶囊、耗时与内联 `+N −M` 摘要）与清晰时间轴。

### Tap Web CLI 架构解耦、发送中断融合、20 MiB 文件上传与模型切换

- **Web 端统一 CLI 适配器注册架构、中断去泡与跨端执行态同步**：
  - 新增 `apps/web-tap/src/cliAdapters/`（`types.ts`、`claude.ts`、`codex.ts`、`generic.ts`、`index.ts`），通过 `getCliAdapter` / `registerCliAdapter` / `unregisterCliAdapter` / `listCliAdapters` 统一收口 Claude Code、Codex 与通用终端的显示名、图标键、Skill 前缀（`/` 与 `$`）、中断字节（`\x1b` / `\x03`）、中断标记匹配、运行期 `model(effort)` 解析与 `/model`/`/effort` 命令构造，并重构 `format.ts`、`turns.ts`、`completion.ts`、`useComposerCompletion.ts`、`Sidebar.tsx`、`AgentIcon.tsx`、`Conversation.tsx` 与 `SessionView.tsx` 对接适配器，方便后续接入新 CLI。
  - 修复中断后残留「正在思考…」与孤立中断气泡：`turns.ts`（`groupTurns` / `stableTurns`）将 `[Request interrupted by user]`、`[Request interrupted by user for tool use]` 与 `<turn_aborted>` 折叠至所属（或首条）轮次，不再生成虚假用户提问气泡；`Conversation.tsx` 渲染安静的 `.tap-turn-interrupted`（`已由用户中断` / `Interrupted by user`）状态胶囊，并在收到 `interruptedAt`、日志中断标记或已落定 `TerminalStatus.activity` 时立即清除 `awaitingResponse` / `flowing` / `.tap-turn-live`（附 2.5 秒防回显抑制窗，同时向 `SessionView` 上报 `onBusyChange` 与 `onRuntimeModelChange`）。
  - 跨端同步实时执行状态：`crates/web-protocol`（`TerminalStatus.activity`）、`apps/server`（`ws.rs` / `api.rs`）、桌面桥接（`web_device.rs`、`web_daemon.rs`、`useWebDeviceBridge.ts`）与 Tap `useWorkspace.ts` 统一透传 `idle | running | attention | done | failed`，让 Tap 在切回会话或页面重连后也能准确识别 CLI 运行中/结束状态。
- **输入框交互升级与 20 MiB 统一文件上传通道**：
  - 发送/中断位融合：移除左下角独立「中断」按钮与分隔线，在右下角 `.tap-composer-send` 统一承接——CLI 执行中且草稿/待发附件为空时主按钮变形为红色可点中断钮（`.tap-send.is-stop`，即使正在上传附件也不阻塞中断）；有待发输入时保留主发送钮并在其左侧显示紧凑中断钮（`.tap-send-stop`）。
  - 统一 20 MiB 文件上传与渲染：工具栏与 `+` 菜单改为 `Paperclip`「上传文件」，支持多选、文本域及 `Terminal.tsx` 内粘贴任意文件（`clipboardFiles`）、以及整个输入卡拖放高亮上传（`.is-dragging`），校验 20 MiB 上限并按类型分别展示 56×56 图片缩略图（灯箱预览）或 `.tap-composer-file-chip` 文件芯片（文件名 + 格式化大小 + 移除）；对话 `UserBubble` 自动剥离通用文件附件路径并区分展示图片画廊或 `.tap-attachment-pill.is-file` 文件徽标。
  - 20 MiB 临时中转通道：服务端 `apps/server/src/attachments.rs`（`AttachmentStore`，单文件 20 MiB / 总缓存 100 MiB / 最多 32 个 / 5 分钟 TTL）新增独立挂载于 1 MiB 操作限制之外的 `POST /api/attachments/upload`（严格校验源站、登录态、设备归属及单段安全文件名）与 Bearer 设备鉴权、一次性下载即删的 `GET /api/device/attachments/{uploadId}`；桌面端新增 `web_device_download_staged_attachment` 与 `terminal.attach_file` 能力/操作，保留既有 1 MiB `/operations` 限制、旧主机图片回退（`terminal.attach_image`）及旧主机非图片上传升级提示（`fileUploadUpgradeRequired`）。
- **AGY 风格模型与思考强度切换**：
  - 后端安全发现：`src-tauri/src/features/agents/model_catalog.rs`（`agent_model_catalog_read`）与 `src/features/terminal/lib/webTerminalModels.ts`（`executeTerminalModels`）通过 `terminal.models` 能力按严格白名单只读读取本机或 WSL 会话配置——Claude 读取 `settings.json` / `settings.local.json`、`modelPicker.options`、`modelSettings` 与 `env.CLAUDE_CODE_MODEL_CAPABILITIES`（支持 `[1m]` 等后缀匹配与默认别名回退）；Codex 读取 `config.toml`、`model_catalog_json`（严格规范 `CODEX_HOME` 边界 containment，拒绝 `..`、越界文件与符号链接逃逸）及 `models_cache.json` 回退；上限 100 项、过滤控制字符/换行、对 SSH/不支持工具返回 `unsupported` 并在 `await` 后重新校验会话绑定，绝不导出 Token、API Key、Base URL、请求头或无关环境变量。
  - 前端模型/推理强度控制：新增 `useSessionModels.ts` 与 `ModelControls.tsx`，在工具栏渲染紧凑模型与推理强度胶囊及遵循 Tap 弹层栈的向上浮层（不使用 `<dialog>.showModal()` 或 `inert`，超过 6 项提供搜索过滤，支持自定义模型 ID 应用、`runtimeModel` 与乐观状态对账、执行中自动禁用），选中后直接向原生 PTY 发送 `/model` 或 `/effort` 而不误触发「正在思考…」，并在 `zh-CN`/`en-US` 与浅/深双主题下完整生效。

### Tap Web 新建会话模型发现放开、启动态修正与项目导航重塑

- **未绑定/新建会话模型目录放开与 Claude 别名解析**：
  - `src-tauri/src/features/agents/model_catalog.rs` 新增专用 `validate_model_catalog_request` 校验（放行空 `cli_session_id`，继续严格校验 `terminal_session_id`、非空 `cli_session_id` 长度与控制字符、`cwd`、`launch_args`、`config_root` 及环境字段），`src/features/terminal/lib/webTerminalModels.ts` 移除 `cliSessionId` 前置拒绝并在 `await` 后基于稳定身份字段（`terminalSessionId`、`agent`、`environment`、`cwd`、`configRoot`、`wslDistroName`）重校验会话上下文，使新建或未绑定会话即可直接发现模型与思考强度。
  - `build_claude_catalog` 仅读取白名单允许的 `env.ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU}_MODEL`（`settings.local.json` 覆盖 `settings.json`，绝不读取或导出凭据及其他环境变量），将 `"opus"` / `"sonnet"` / `"haiku"` 别名解析为 `modelPicker.options` 中的具体模型 ID 并同时按解析后 ID 与原始别名保留每模型默认思考强度；`ModelControls.tsx` 模型弹窗新增顶部自动刷新与手动刷新按钮（`RefreshCw`），明确区分加载中（`modelCatalogLoading`）、旧主机缺少 `terminal.models` 能力（`modelCatalogNeedsHostUpdate`）与读取失败重试提示（`modelCatalogRetryHint`）。
- **修复新建/空闲会话启动输出误显示红色停止钮**：
  - 修复 `Conversation.tsx` 中 `conversationBusy` 因独立包含 `|| flowing` 导致新建会话收到 CLI 启动横幅、Resize 重绘或普通 PTY 输出时误亮红色「停止」钮并禁用模型/强度选择器的问题：`conversationBusy` 现收紧为 `hostActivity === "running" || awaitingResponse || (openTurn && flowing && !settledHost)`（`openTurn` 仅当末轮存在 `prompt` 且尚无 `answer` 与 `interrupted` 时成立）。
- **左侧项目树交互修复、快捷启动器与工作区启动台**：
  - `projectTree.ts` 与 `Sidebar.tsx` 移除隐藏单会话折叠箭头的 `isDirectSingleSession` 逻辑，新增 `flattenProjectNodes` 与 `sessionDisplayLabels`：0 会话且无 Worktree 的空闲项目不显示假箭头（`.tap-folder-indent` 占位）、点击项目行直接启动会话；有 ≥1 个会话或 Worktree 的项目永久保留独立可点 `.tap-folder-caret`（`<ChevronRight />`）折叠箭头、`#1`/`#2` 多会话编号、`.is-live` 运行脉搏、同项目 `+` 并发新建与二次内联确认 `×` 关闭（`.tap-row-end.is-confirm`，同步覆盖顶部「运行中」区）及未启动 Worktree 快捷行。
  - `Settings.tsx` 中的 `NewSession` 升级为带置顶搜索框（过滤分组/项目/路径/Worktree，支持 `ArrowUp`/`ArrowDown` + `Enter` 启动）、CLI 筛选胶囊（`全部` / `Claude` / `Codex` / `终端`）、运行计数徽标与可点击 Worktree 分支胶囊的快速启动器；`App.tsx` 未选中会话时展示运行中快捷恢复卡、最多 6 个非 SSH 快速启动项目卡与「浏览全部项目…」入口；`SessionHeader.tsx` 顶栏 `⋯` 菜单新增「在此项目新建会话」。

### 远程连接配置体验简化

- **模式拆分与自动识别**：将「设置 → 远程连接」拆分为「本机 Web 服务（默认）」与「连接远程服务器」两种模式，消除原本两张底层设施卡片的重复填写与割裂感；若升级用户已配置指向非本机的远程 `serverUrl` 且本机服务未运行，首次加载自动切入远程模式（不覆写用户手动切换）。
- **本机模式一键启停与自动配对**：
  - 新增统一本机编排命令 `web_remote_enable_local` / `web_remote_disable_local` 与脏状态感知单主按钮（「开启 Web 服务」/「保存并重启」+「还原更改」/「停止服务」）；内嵌服务启动时在端口绑定与管理员凭据同步后原子执行幂等 `LocalAutoPair`（独立部署的 `apps/server` 不受影响，保留 Dev 与安装版各自独立 `clientId` 及已有远程令牌，启动失败时回滚配置、凭据与当次新铸造令牌），自动同步回环设备配置并即时连入本机设备。
  - 修复冷启动顺序：桌面自启改为先启动内嵌 Web 服务再启动本地设备连接，消除本机模式开机瞬间的 `os error 10061` 告警；停止本机服务仅断开指向回环地址的本地设备连接，不干扰已配置的独立远程服务器。
- **三合一访问范围、就绪操作栏与 DHCP 一键恢复**：
  - 本机模式提供「仅本机访问 / 局域网或虚拟组网 / 自定义域名与 HTTPS 反向代理」三预设；局域网/虚拟组网自动预览 `http://<网卡IP>:<端口>` 并保留单一显式内网 HTTP 风险勾选（绝不静默默认开启，未勾选时以独立边框子框醒目提示），同时通过 `preferredInterface` / `bindIpMissing` / `suggestedRebindIp` 检测 DHCP 网卡 IP 失效并提供一键重绑重启。
  - 校验与错误引导同步升级：清理遗留的「高级网络设置」过期文案，中英文提示统一指向当前真实控件位置；本机与远程模式在提交前校验或后端返回校验错误时自动切换预设/展开折叠区、平滑滚动聚焦并短暂高亮目标控件，同时在内联语义提示条提供一键跳转按钮（如「去勾选信任确认」「改用自定义域名 / HTTPS」「去填写 HTTPS 域名」「去填写管理员密码」「前往高级设置修改」「定位到内网信任开关」等），消除重复红黄双提示。
  - 服务运行后直接展示就绪操作栏（有效访问地址、「在浏览器打开」、「复制地址」、本机桥接状态与内联即时手机扫码二维码）；首次未配置管理员密码时以明确必填提示替代“留空表示保持不变”（已配置后折叠为「修改管理员账号 / 密码」），端口、手动监听、设备名、统一开机自启、终端批处理上限、壁纸上传与重置设备统一收纳至折叠「高级设置」。
  - 交互与视觉细节打磨：升级设置页 `SegmentedControl`（含「本机 Web 服务 / 连接远程服务器」与「访问范围」分段切换）在浅/深双模式下的凹陷轨道、主色描边高亮滑块与文字对比度；本机局域网网卡选择由扁平下拉重构为分类卡片网格（默认过滤回环、`0.0.0.0`/`::`、APIPA `169.254.x.x`、IPv6 链路本地 `fe80::` 与组播地址，优先展示「局域网」与「虚拟组网」网卡，虚拟/代理网卡与全局 IPv6 收纳至可按需展开的「显示其他虚拟网卡 / IPv6」并始终保留当前已选监听地址）；统一本机高级设置与远程连接多列表单的标签/输入框/说明顺序，修复多列输入框高低错位问题。
- **Web 端受信任局域网 HTTP 手机扫码对齐**：`AuthStatusResponse` 新增 `trustedNetwork` 字段（`/api/auth/status` 仅在已登录状态下暴露，未登录恒为 `false`），经典 Web `MobileQr` 与桌面端保持一致——支持非回环 HTTPS 及已显式启用受信任网络的非回环 HTTP 生成手机扫码二维码，继续禁止回环地址扫码；中英文文案同步更新。

### Hook 外部终端隔离与策略开关

- 修复全局挂载的 Claude Code、Codex CLI、Kimi Code、Grok Build Hook 在外部终端或 IDE 中运行时仍通过本地 `daemon.json` 发现并向 CLI-Manager 上报，导致未打开任何内置终端时仍收到误通知/弹框的问题：
  - 新增「设置 → Hook → Hook 通知 → 接收外部终端 Hook」开关（`hookAcceptExternalEvents`，默认关闭，即**仅托管终端**，归入偏好同步），不修改用户已安装的全局 CLI Hook 配置文件。
  - **源头门禁（`__hook` 客户端）**：缺少 `CLI_MANAGER_TAB_ID` 或携带 `external:*` 且未开启外部接收时，直接静默退出（`exit 0`），不读取 stdin、不连接 daemon、不写入诊断日志；托管终端（含 WSL 与旧终端在 daemon 重启后的 `daemon.json` 端口重连）保持原样工作。Antigravity CLI、Pi Agent 与 OpenCode 维持仅限内置托管终端。
  - **全链路防御纵深**：后端 HTTP 接收（返回 `204` 丢弃，保留 Antigravity 非法 `external:*` 的 `400` 校验）、Daemon 投递、第三方 Webhook 派发与前端 `claude-hook-notification` 监听（覆盖 Replay、子任务分屏、任务栏闪烁、应用内 Toast 与系统通知）统一拦截未放行的 `external:*` 事件；后台无前端客户端时的 `maybe_activate_app_for_hook` 永不对 `external:*` 拉起窗口。

### 项目配置

- 修复新建、编辑及克隆项目弹框中「环境变量（JSON）」字段旁 `?` 帮助浮层无法点击复制的问题（#299）：鼠标移向「复制」按钮跨越间距或触发焦点切换时不再立即收起，支持悬停延迟关闭、点击 `?` 固定展开/再次点击或外部点击收起、键盘聚焦展开及 `Escape` 关闭并将焦点还回触发按钮；并修复「环境变量（JSON）」标签与 `?` 图标垂直未对齐的问题。

### 设置页视觉改版（首期）

- **全局壳层与 Linear / Raycast 极简精致风视觉底座（全 19 页生效）**：
  - 重构 `.settings-scope` 明暗双模式 5 级表面色阶、3 级低噪细边框与轻卡片投影，修正浅色模式下导航底色亮于画布、大面积高饱和淡蓝选中态及说明文字对比度偏深（`themes.css` `--on-surface-variant`）的问题，并使 `AppMantineThemeProvider` 的 `fontSizes.sm` 与 `--settings-font` 对齐。
  - 为 `SettingsLayout` / `SettingsTopBar` 保持右侧全宽流体填充（配 `clamp(24px, 3vw, 40px)` 响应式留白），顶栏补齐底部分隔微线，消除全屏下左右两侧出现大片空白的问题，同时避免 `应用主题` 分段控件「跟随系统」文字换行；同步更新 `.trellis/spec/frontend/settings-visual-contracts.md` 视觉契约。
  - 左侧导航（`SettingsNav` / `SettingsModal`）在不改变 `SETTINGS_TAB_ORDER` 顺序的前提下划分为 5 个逻辑分组；`SettingsIcons` 中的 `NavTile` 重构为 Raycast 低饱和微透色块 + 细描边 + 自适应符号（`classic` 保留单色线性图标，首页图标不变）。
  - 新增自适应 `auto-fill` 与基于 `@container settings-page` 的 `.settings-palette-grid`、`.settings-skin-grid`、`.settings-choice-grid`、`.settings-toggle-grid`、`.settings-sortable-list` 等纯 CSS 布局类，既修复 `SimpleGrid type="container"` 在常规窗口宽度下导致 2 列网格塌陷的问题，又支持全屏宽屏自动扩展为多列排布。
- **首期 6 个纯界面设置页精修（零业务逻辑改动）**：
  - **通用（`GeneralSettingsPage` / `DataStorageSection`）**：12 套浅/深色调色板升级为微缩 UI 预览卡，界面字号滑块与字色拾色器收拢为紧凑 `SettingsRow`，数据存储区迁入标准 `SettingsSection` 与 `.settings-subpanel` 容器。
  - **侧边栏（`SidebarSettingsPage`）与终端信息栏（`TerminalStatusBarSettingsPage`）**：取消「精简模式」双层蓝框嵌套，恢复标准 `SettingsRow`；「侧栏密度」与「侧边面板皮肤」改为 2 列选择卡；「终端工具栏」10 项开关改为 2 列紧凑网格；统计/监控/终端信息栏拖拽列表改用轻量分隔行。
  - **快捷键（`ShortcutSettingsPage`）**：合并零碎单控分组，按键绑定改为分组内扁平分隔行与立体感 `Kbd` 键帽。
  - **开发者（`DeveloperSettingsPage`）与关于（`AboutSection`）**：统一开关前置图标微底徽章与 Linux 诊断代码块；重构关于页头部、更新卡片、2 列资源外链与作者卡，并修正暗色主题下更新下载按钮使用 `--on-primary` 前景色。
  - **按钮配色遵循主题令牌**：移除 `themes.css`、`focus-controls.css` 与 `notifications-actions.css` 中 `saas-analytics-dashboard` / `investment-platform` 等遗留双色渐变主按钮样式及硬编码白色前景色（覆盖供应商页「新增供应商」「已保存」等 `.native-provider-control--primary` 与通用 `.ui-btn-primary` / `.ui-primary-action` / `.ui-worktree-prompt-action-primary` 按钮），统一改为严格遵循当前主题的 `--primary` / `--on-primary` / `--accent-hover`，并使 `.settings-scope` 内的 `.native-provider-control` 控件外观对齐设置页标准尺寸与边框。
- **第 2 期批次 1（5 个高频设置页界面重塑，零业务逻辑改动）**：
  - **终端（`ThemeSettingsPage` / `TerminalThemePresetGrid` / `TerminalBackgroundSection`）**：终端颜色组与 Shell 扫描列表迁入 `.settings-flat-list` + `.settings-color-swatch-input` 统一拾色器；5 项行为选择器改用 2 列 `.settings-form-grid`；批量分屏与背景设置消除嵌套 `<Card>` 并采用 `.settings-subpanel` 与 `.settings-bg-controls-grid` 紧凑排布；终端主题卡顶部新增微型命令行预览条并按 `auto-fill` 铺满行宽，预览分段开关与搜索框同行并列。
  - **命令模板（`TemplateSettingsPage`）**：左右面板统一采用 `.settings-template-panel` 与微底线顶栏，模板图标与命令/副标题改用等宽紧凑规格，作用域选择器收拢入 `.settings-form-grid`。
  - **同步（`SyncSettingsPage`）**：明文警告与旧蓝/黄硬编码提示迁移为语义低噪 `.settings-callout`，备份方式迁入标准 `SettingsRow`，WebDAV 表单改用 `.settings-form-grid`，云端快照列表改用 `SettingsSection` + `.settings-flat-list`，并修正「撤销最近一次恢复」按钮宽度。
  - **远程连接（`WebServerSettingsSection` / `WebDeviceSettingsSection` / `WebMobileAccess`）**：移除 `bg-primary/5 border-primary/25` 蓝底卡片与手动分割线，迁移至标准 `SettingsSection`、`.settings-form-grid`、`.settings-disclosure-trigger` 与语义 `.settings-callout`，并统一二维码白底容器圆角边框。
  - **历史会话（`HistorySourceSettingsPage`）**：智能标题、目录备份与各 CLI 来源统一迁入 `SettingsSection`、`.settings-form-grid`、`.settings-subpanel` 与自适应 `.settings-card-grid` + `.settings-source-card`。
- **第 2 期批次 2（6 个复杂设置页视觉精修，零业务逻辑改动）**：
  - **模型价格（`ModelPricingSettingsPage`）**：表格边框/悬浮与次要操作按钮改为设置页中性低噪令牌，上下区外框迁入 `.settings-template-panel`，缺失模型改用 `.settings-flat-list`，同步候选审查改用 `.settings-subpanel`，编辑弹框 4 项价格改为 2×2 `.settings-form-grid`。
  - **桌面宠物（`DesktopPetSettingsPage`）**：`ToggleRow` 接入标准 `SettingsRow`，4 个区块迁入 `SettingsSection`，提示条改用语义 `.settings-callout`，已安装与目录网格改为自适应 `.settings-pet-grid` + `.settings-pet-card`（内置微幅选中高亮）。
  - **状态栏（`StatuslineSettingsPage` / `StatuslineProfileBar` / `CodexStatuslineEditor` / `AgyStatuslineEditor`）**：顶部工具切换栏收敛为不铺满的 `SegmentedControl` + 导入导出操作组；Claude、Codex 与 Agy 外层面板与内部子区分别统一至 `.settings-template-panel`、`.settings-subpanel`、`.settings-flat-list` 与 `.settings-form-grid`，外部配置警告条改用 `.settings-callout[data-tone="warning"]`。
  - **SSH 主机（`SshHostsSettingsPage`）**：修复顶栏按钮原引用未定义 `.ui-button-*` 类名的问题并切换为 `.settings-ssh-btn` 主题令牌；工具栏、后台安装队列、主机树与分级行迁入 `.settings-ssh-toolbar` / `.settings-ssh-tree` / `.settings-ssh-group-header` / `.settings-ssh-row`，错误提示改用 `.settings-callout`。
  - **MCP 与 Skills（`ExtensionCompactRow` / `GlobalMcpPanel` / `GlobalSkillsPanel` / `SkillInventoryPanel`）**及**供应商（`NativeProviderTypeTabs` / `NativeProviderCommonConfigSection` / `NativeProviderCatalog` / `NativeProviderCard`）**：统一行卡片 `.settings-ext-row`、空状态 `.settings-empty-box`、状态提示 `.settings-callout`、Skill 库存列表 `.settings-subpanel` + `.settings-flat-list` 以及供应商选项卡与图标徽章表面层级。
  - **交互与外观微调**：移除设置左侧导航顶部的「筛选设置…」输入框及其本地过滤逻辑（保留 5 组导航分组），并取消设置页内输入框聚焦时的外圈高亮轮廓与阴影效果（保留按钮等可点击控件的键盘 `:focus-visible` 焦点提示）。

## [V1.5.3] - 2026-11-27

### Windows 安装与卸载进程清理（2026-12-03）

- 修复安装／卸载前清理的退出竞态：主窗口在关闭、等待或身份复核后自然退出，以及系统仍保留已退出进程对象时，不再仅因 PID 可枚举就判定停止失败；仍校验精确安装路径与进程启动时间，保留托盘进程强制退出和真实权限／超时错误。
- 安装与卸载清理按阶段记录到临时目录 `CLI-Manager-install-cleanup.log`／`CLI-Manager-uninstall-cleanup.log`，失败提示指向日志与安装器详情；连续重试保留前次结果，日志有容量限制、不记录发现文件或令牌。
- 增加确定性退出竞态、跨安装隔离、日志脱敏和隔离 NSIS 生命周期回归；不按名称批量结束 WebView2，不修改卸载的数据删除选项。

### 历史统计查询（本地修复，2026-12-02）

- 历史列表的常驻索引不再保留每个会话的逐次用量和 Token 趋势。兼容升级旧缓存；更新单个会话不再重写其他会话的上述明细。已入库统计仍按日期查 SQLite，旧来源按需读取；原始会话和请求日志不删除。

- 修复查询「今日用量」或指定日期时，后端仍一次加载全部历史用量事件的问题。历史目录现按会话与时间索引取数，逐行聚合；不再缓存整套逐事件明细。跨日会话按事件发生时间归属，路由去重仍保留必要的完成时间匹配窗口。

- 2026-12-02 本地定制：取消系统提交量达到 85% 或 95% 时的应用内弹窗；保留状态栏、后台诊断日志和 WebView2 崩溃恢复。

### 版本信息

- 桌面应用及本地辅助程序的 npm、Tauri、Rust 和 Windows 资源版本同步至 `1.5.3`；独立 SSH Agent 的版本不变。

### Antigravity CLI（agy）

- 项目 CLI 预设新增 `agy`，与 Gemini CLI 分开识别。按原生会话 ID 恢复时使用 `--conversation`，不回退到当前目录的“最近一次”；无法验证来源或运行环境的记录保留为只读。
- 新建、编辑和复制终端配置时，CLI 工具下拉框按命令或显示名称实时筛选；未筛选时 `agy` 紧跟 `pi`，无匹配时保留自定义命令。
- 可为本机或指定 WSL 发行版安装被动 Hook，接收开关默认关闭。只向对应终端报告调用、空闲或失败，不改工具审批；未启用时仍可使用历史。
- 修复 `agy 1.5.17` 触发 Hook 时传入 `transcript_full.jsonl` 导致路径校验失败的问题：被动 Hook 校验现在同时兼容 CLI `brain/<conversationId>/.system_generated/logs/` 下的 `transcript.jsonl` 与 `transcript_full.jsonl`（继续拒绝 App/IDE 路径、路径穿越、会话不匹配与其他文件名），恢复 `SessionStart` / `PreInvocation` / `Stop` 回调与侧边栏实时统计会话绑定。
- 历史优先读取 CLI 转录；没有 CLI `brain` 时兼容旧 App 根，默认根目录从系统用户目录解析。工作区映射优先读取 `conversation_summaries.db` 的 `workspace_uris`（兼容回退 `history.jsonl`，多工作区冲突保持歧义拒猜）。保持 `transcript.jsonl` 作为会话身份与主路径，详情展示与全文搜索对截断的长消息按行从同目录 `transcript_full.jsonl` 补全（缺失、滞后或越界时自动回退 `transcript.jsonl`）并联动目录缓存指纹刷新。已核对 `agy 1.5.17` `PLANNER_RESPONSE` 的 `model`、`input_tokens`、`output_tokens` 与 `cache_read_tokens` 逐调用增量语义，打通 Antigravity 用量、模型分布、趋势解析与历史/实时统计看板展示（旧版无 Token 记录仍标记缺失，不用 0、状态栏或无交互模式的数据替代）。
- 「设置 → 状态栏」新增独立的 agy 方案、样例预览和显示模式（原生、自定义、叠加）。替换已有外部命令需确认，恢复操作不会覆盖安装后的手工修改。

### 代理配置

- 「设置 → 代理配置」新增全局代理与按 Agent（与新建项目「CLI 类型」一致）代理设置，采用可折叠全局代理卡片 + 按 Agent 左右分栏（Master-Detail，支持「全部 / 已覆盖」筛选与独立未保存草稿）的铺满式自适应布局（随设置面板全屏伸展，统一跟随主题语义色与 Apple 分组式视觉语言）；支持分栏填写代理类型（`HTTP` / `HTTPS` / `SOCKS5` / `SOCKS5H`）、服务器地址、端口、可选认证（用户名/密码）、`NO_PROXY`（在服务器地址栏粘贴完整代理 URL 可自动拆分填充）、TCP 连通性测试，以及从全局代理或其他已配置自定义代理的 Agent 一键复制配置（含认证与 `NO_PROXY`，菜单预览自动剥离凭据）；Agent 与项目均支持 `跟随全局 / 自定义 / 直连` 三态。
- 新建、编辑及克隆项目弹框新增默认收起的「代理配置」折叠区块，折叠头部实时展示生效来源摘要，保存前校验地址并在异常时自动展开提示。
- 启动内置终端（含本地 Shell、WSL、Worktree 及显式配置自定义代理的 SSH 项目）时按 **项目级 > Agent > 全局** 优先级动态注入 `HTTP_PROXY`、`HTTPS_PROXY`、`ALL_PROXY`、`NO_PROXY`（自动合并 `localhost,127.0.0.1,::1` 保护本地 Hook 与路由，不写入持久化会话快照、不注入外部终端）；`直连` 模式显式清除继承自宿主的代理环境变量，备份导出自动剥离代理 URL 凭据。

### 终端、历史与回放

- 修复在普通终端手动启动 CLI 时 Hook 错绑其他会话、导致实时统计无数据的问题。
- 历史标题跳过 Claude 本地命令注入块，带参数斜杠命令保留命令与参数；合并 agy 解析改进后同步递增三类历史缓存版本，确保旧索引重新计算。
- 历史目录按消息差量写入、仅在满足阈值时整理，减少刷新卡顿和数据库膨胀。
- 回放快照仅保存必要的变更文件信息，旧回放会话按 7 天保留策略清理，收缩主数据库。

### 已知限制

- 项目代理认证信息不包含在本机恢复安全快照中；备份下载、导入失败后的回滚或撤销恢复可能清除已有代理用户名和密码，届时需重新填写。

### 回归验证

- 启动回归测试接入真实代理解析函数与默认偏好，覆盖代理功能加入后的 Codex 隔离、DSH 启动和 CLI 会话恢复，避免测试加载器缺少依赖导致误报。
- 合并远程性能优化时补齐 agy 来源不匹配分支的变更计数返回值；按职责拆分回放数据库维护代码与历史增量目录测试，保持单文件架构限制，并更新历史指纹静态契约测试。

## [V1.5.2] - 2026-11-24

### 版本信息

- 桌面应用与辅助程序版本统一为 `1.5.2`，同步更新 npm、Tauri、Rust 及 Windows 版本资源。

### 终端会话恢复

- 恢复普通 Shell 会话时不再自动重跑之前的启动命令（如编译、启动服务），也不会改为执行项目默认启动命令，只贴回历史画面并打开可直接输入的 Shell；原命令仍保留在标签信息中。Codex、Claude、Grok、Kimi、DeepSeek TUI 会话仍按原方式续接对话。
- 修复关闭软件再恢复普通 Shell 会话时，新输出与恢复的历史画面重叠的问题：新建的 ConPTY 默认从空白视口左上角开始，并以绝对坐标重绘 PowerShell/CMD 输入行；现在贴回历史后先将其推入回滚区再接收新输出，历史完整保留在上方。系统 ConPTY 首帧清屏也不再擦掉恢复的历史画面。
- 修复分屏、拖动标签导致终端重挂后，输入回显或命令输出落到错误行、Claude Code 等 CLI 界面重绘错位的问题：重挂时按原样恢复光标位置、滚动区域与文字样式，不再把光标挪到底部另起一行。

### 侧边栏实时统计

- 修复会话日志持续写入但修改时间未变时，侧边栏消息、Token 和工具统计需要手动刷新的问题。

### macOS 终端粘贴

- 修复 Kitty 键盘协议启用时 `⌘V` 被编码成终端按键、导致无法粘贴的问题。

### 项目分组与设置

- 新建、编辑和克隆项目时，分组列表沿用历史会话项目树的文件夹图标和选中高亮。父组名称加粗，子组按层缩进并显示分支线，当前选项带勾。
- 修复子分组和项目无法拖回根目录的问题；移动到根目录后保留原有路径。
- 模型价格搜索移到表格上方，表格高度随可用空间调整。
- 实时统计与 Git 变更的合并开关改名为「侧边栏快捷切换」；合并面板标签与终端操作侧栏使用统一图标。

### 历史会话布局

- 查看历史会话时隐藏底部终端状态栏并释放其占位，让历史面板延伸至底部区域，避免浅色历史界面与深色终端状态栏突兀拼接；切回终端后恢复状态栏，全屏模式保持原有行为。

### 设置页视觉与 Hook 改版

- 重建设置页明暗双主题的 5 级表面层级（导航栏 / 画布 / 卡片组 / 内嵌子层 / 控件）与 3 级边框层级（外卡结构线、内部分隔线、控件边界），修正默认及多套浅色主题下 `--surface-container-low` 与卡片底色坍塌导致的区块边界不明显问题，同时恢复嵌套子卡片边框底色并修复配对主题下 `SegmentedControl` 选中滑块与轨道同色的问题。
- 统一重构「设置 → Hook」全部 6 个 CLI Hook 桥接卡片（Claude Code、Codex CLI、Kimi Code、Pi Agent、Grok Build、Antigravity CLI）：新增 `CliHookBridgeCard` 与 `LegacyCliHookBody`，统一展示品牌图标、单行说明、实时状态徽章、垂直对齐的总开关与折叠箭头，修复关闭总开关时渲染空边框盒的问题；将 Antigravity CLI 纳入统一卡片折叠与顶部「刷新全部 Hook 状态」，并补全设置入口与弹框说明及双语文案。

### Antigravity CLI Hook 协议与挂载修复

- 修复 Antigravity `Stop` 事件的 `terminationReason` 解析：支持官方大写 `ExecutorTerminationReason`（`NO_TOOL_CALL`、`TERMINAL_STEP_TYPE`、`INJECTED_RESPONSE` 映射 `Stop`；`ERROR`、`MAX_INVOCATIONS`、`MAX_FORCED_INVOCATIONS`、`MAX_TOKEN_BUDGET_EXCEEDED`、`TERMINAL_CUSTOM_HOOK` 映射 `StopFailure`），并将 `USER_CANCELED` 映射为 `Interrupt`，静默清除对应终端 Tab 运行状态且不触发通知或任务栏闪烁。
- 将空字符串 `transcriptPath` / `hookEventName` 视作缺省避免误丢弃事件；stdin 读取上限从 64 KiB 提至 2 MiB 以容纳长 `lastUserInput`；`PreToolUse` 被动兜底响应由 `allow` 修正为 `ask`。
- 优化 `hooks.json` 挂载与状态校验：精确识别 CLI-Manager 自有的旧版本、迁移路径、旧正斜杠命令或停用条目为可修复的 `PartialInstalled`（外来源或非法配置仍保留 `Conflict` 保护）；修正展示路径中 `\` 与 `/` 混用，剥离 Windows `\\?\` 前缀并为简单盘符路径使用原生反斜杠、PowerShell 包装补齐错误与进度首选项、Hook 超时调至 10 秒、WSL 补充 `test -x` 校验、首次安装硬链接不支持时安全回退并兼容 UTF-8 BOM。
- 修正无 WSL 环境的 Windows 主机在 Antigravity Hook 设置下误报“无法列出 WSL 发行版”警告及展示多余单选项环境选择器的问题：未探测到有效 WSL 发行版时静默隐藏 WSL 提示与环境选择框，并移除与头部状态徽章重复的「部分已安装」正文提示条。

## [V1.5.1] - 2026-11-15

### Windows 便携包资源

- 修正便携包回归测试的 Windows 输出路径比较：通过文件系统解析真实路径，兼容盘符大小写及 `RUNNER~1`/`runneradmin` 等 8.3 长短路径别名，避免 ZIP 内容正确但 CI 误报失败；夹具覆盖小写盘符并新增真实 8.3 路径回归。
- 修复 Windows 发布已完成安装包构建、制作便携 ZIP 时仍因 `target/release/apps/web/dist/index.html` 缺失而失败的问题；便携包直接读取已构建的 Web/Tap 输出及原始资源目录，二进制与资源输入可独立指定。
- 保留便携包内 `resources/`、`apps/web/dist/` 及 Tap 嵌套脚本、字体布局；新增真实 PowerShell 打包回归并接入 Windows 发布检查，覆盖无 Cargo 资源副本、过期副本、空格路径和缺失输入不破坏已有输出。

### Web 设备连接状态

- 修复独立 Web daemon 已连接并配对成功、设置页仍停留在“正在连接”的问题；桌面设备状态查询及启停回执发布到共享状态来源，远程连接页复用全局 3 秒查询同步连接、配对、断开和重连状态。
- 重叠状态查询合并为一次 IPC，较早请求的迟到回执不再覆盖已接收的较新状态；原生事件只触发权威查询。重开页面回放最近状态，配置草稿及保存期间的新编辑继续按提交版本保护，重复快照不触发额外界面更新。

### Windows helper 构建

- 独立 helper 在 Windows MSVC 最终链接时显式选择与 Tauri 一致的运行库，修复构建目录中的占位 `msvcrt.lib` 导致 `LNK4003`、`__security_cookie` 等符号未解析及打包前 helper 编译失败的问题；覆盖 daemon、Web daemon 与 Codex proxy 的开发及 release 构建。
- 新增真实 C `/GS` 对象与 Rust 探针的原生链接回归验证，复现占位库遮蔽并验证修复后程序可运行；保留既有版本资源及本地/正式打包配置。

### Tap 对话 Skill 补全

- 对话输入框输入 `/` 改为本地 Skill 候选，不再打开 CLI 原生菜单；发送斜杠消息也不再自动显示原生面板或抢走焦点。候选通过当前终端的只读能力诊断发现，排除禁用、无效及被覆盖项，不列出 CLI 内置命令。
- Enter/Tab 或点击只填入草稿，保留后续参数及 `@` 文件引用；Claude 使用 `/skill-name`，Codex 使用 `$skill-name`，由用户发送后交给原 CLI 执行。新增 Skill 能力声明、旧主机/未绑定/读取失败提示及中英文文案，保留输入法、手机输入和会话隔离。
- 修复 Codex 自定义 `CODEX_HOME` 及链接 Skill 漏识别：优先使用会话启动环境中的配置根，未显式提供时由本机/WSL 各自的环境解析；Codex 扫描用户级与项目/Worktree 符号链接和 Windows Junction，按规范路径防止循环，并保留深度、数量、路径枚举及清单大小限制。

### Tap Codex 对话读取可靠性

- Codex 对话日志按绑定 UUID 实时定位，绕过历史目录缓存及其他会话正文读取；修复目录缓存仍指向已移动日志时，对话视图无法读取当前会话的问题。消失的增量日志缓存条目及时淘汰，后续读取重新定位，保留身份、项目路径及歧义校验。
- Tap 操作请求的 60 秒期限覆盖创建和轮询 HTTP 本身，修复网络请求一直不返回时占住对话读取、后续输出无法刷新的问题；到期释放请求并忽略迟到结果，可见增量对话沿用现有只读刷新恢复最终回复。

### 文件面板选中提示

- 将“已选中 N 项”计数放入文件面板现有路径副标题行，修复首次选中或清空选择时头部高度变化、列表上下跳动导致鼠标指向相邻行的问题；左侧文件栏、终端文件面板及文件名/内容搜索共用布局，中英文计数与状态播报保留。

### 实时统计长图导出还原

- 修复“复制完整统计长图”与实时面板不一致：导出不再把文本节点的实测宽高冻结成像素，改为按同样的 flex/文本规则重新排版，右上角“N 条”胶囊恢复单行、描边徽标样式不再丢失，不再被撑成贴边的大色块。
- 修复 Token 趋势面积图在长图里变成实心竖条纹：面积填充原来用 SVG `<mask>`，html-to-image 序列化时会把 `url(#id)` 当外部资源抓取并改写，光栅化后遮罩失效；现改为逐段竖向渐变直接填充，与实时面板的“细线 + 向下渐隐”一致。系统资源面板的趋势图同步修正。

### 实时统计工具与扩展计数补全

- 修复 Codex 编排模式（`exec` 脚本内调用 `tools.*`）下实时统计只记 `exec` 一次：现按 `item_completed` 真实执行记录逐个计入命令执行、MCP、文件修改、网页搜索、看图与扩展（如 `clock.sleep`）调用，保留状态、耗时与输入输出摘要；已有真实记录覆盖的静态推断调用不再重复列出，未覆盖的推断项仍仅展示不计数。
- 实时统计侧栏开启子代理聚合，Claude 子代理中的工具、MCP、Skill 与 token 用量计入当前会话；子代理目录改按 Claude Code 实际布局 `<会话>/subagents/` 查找，不再误扫同项目其他会话的子代理，删除会话时的级联范围同步修正。聚合详情以父会话更新时间作新鲜度基准，避免子代理较新时每轮轮询整树重扫。
- 提升历史索引与目录解析版本，旧缓存中的工具计数会在下次索引时重算一次。补充 Codex 嵌套执行记录与子代理目录隔离的回归测试。

### 实时统计 Skill 计数补全

- 修复 Codex 会话的技能统计遗漏：Codex 没有 Skill 工具，加载技能的方式是执行命令读取 `<技能根目录>/<名称>/SKILL.md`，此前这类执行只算普通命令，技能里完全看不到；现按命令去重计为该 Skill，且不额外增加工具调用数。只识别 `skills/` 根下具体技能文件的读取，目录枚举、通配符、`$变量`、`SKILL.md.bak` 等不误计；Claude 用 Bash 读 `SKILL.md`（技能开发场景）也不计入。
- 修复目录化会话详情的技能计数丢失：详情原本只按工具事件行重算 Skill，斜杠命令触发的技能（如 `/trellis:*`）没有对应工具行，经目录读回时技能统计为空；现将会话级技能计数随会话行保存，读回时按名称合并，与实时统计口径一致。
- 提升目录解析 / 历史索引缓存版本，旧物化数据在下次索引时自动重算一次；补充 Codex 技能加载识别与目录回读的回归测试。

### AI Replay 对话时间轴

- 侧栏 AI Replay 重做为单一对话时间轴：按用户 Prompt 聚合轮次并沿竖向轨道按时间排列，顶部概览卡展示会话状态、当前动作的真实目标、轮次/AI 耗时/改动文件/异常统计及对话节奏条；支持按需求、命令或文件搜索与“有改动 / 有异常”筛选，默认贴底跟随最新轮次。
- 轮次标题使用用户真实输入，跳过 CLI 注入的 `<system-reminder>` 等标签，斜杠命令显示为 `/model opus` 形式；命令类工具按实际命令细分为读取、搜索、编辑、验证，执行过程合并连续同类活动，原“详细日志”页签并入每轮底部的可折叠原始事件列表。
- 轮次卡片新增 ↗ 按钮，跳转到历史会话工作区并定位该轮用户消息；会话不在当前项目过滤范围内时，本地会话自动退回全部项目查找。
- 面板改为 Apple 风格分组卡片；新增强调色对比度校正，按卡片底色调整终端 ANSI 强调色明度（不低于 4:1），修复深色主题下蓝、红等颜色难以辨认的问题，仅作用于该面板。

### 历史会话详情路径身份

- 修复从 AI Replay 跳转历史会话总提示“未在历史会话中找到该会话”：会话详情绕过索引直接读文件时，返回的 `file_path` 带 Windows `canonicalize` 产生的 `\\?\` 前缀，与列表路径不一致导致会话 key 失配；现统一沿用请求路径作为会话身份，带前缀的路径仅用于读文件。
- 同一失配使详情轮询的“未变化”判断始终不命中，每次轮询都整份重读会话；修复后未变化的会话不再重复解析。补充直接读文件保留请求路径的回归测试。

### 移除 ccusage 看板

- 删除设置 → 通用 → 用量分析中的 ccusage 开关、WSL 状态与安装说明，分析入口统一打开内置看板。
- 移除外部看板、报告缓存逻辑、工具检测与安装、Rust IPC、专属偏好与同步字段、中英文文案，以及仅供该看板使用的 EChart 封装和 echarts 依赖。
- 新增数据库迁移删除废弃的 ccusage 报告缓存表，保留既有迁移以兼容升级。
- 修正迁移测试将版本 41 作为固定上限的问题，改为检查版本严格递增；补充 v42 缓存清理的 SQLite 事务回归测试，覆盖缺表、空表、有数据、重复清理及其他业务数据保留。

### 辅助程序构建

- 更新 Rust helpers 锁文件，补齐 HTTP 压缩所需的 async-compression、compression-codecs/core 及 Brotli 依赖。
- 忽略 Cargo 在 `src-tauri/helpers/target/` 生成的编译产物，避免将依赖生成代码纳入版本控制和手写代码架构检查。

### 设置分组折叠与架构整理

- 侧边栏设置的行为、面板皮肤、统计卡片、资源卡片和工具栏分组支持独立折叠，记忆展开状态并纳入偏好备份；默认仅展开行为分组。
- 侧边栏与终端外观设置的可折叠分组统一使用卡片边框、背景和内容分隔线。
- 提取设置分组默认值及迁移逻辑、统计项目树筛选逻辑，终端信息栏定义迁移到公开 API 入口，修复文件长度与跨功能私有导入检查问题。

### 通用界面与终端成套配色

- 扩大终端设置外观预览：宽内容区使用 480px 吸顶侧栏，窄内容区在主题库上方整行展示，输出区至少 420px 高；加入命令提示符、分级日志、Diff、选区、光标与完整 ANSI 16 色，跟随当前字体、字号和文字颜色，并统一采用终端背景以修复浅色界面下的浅字问题。
- 终端主题库及预览主题库统一使用 240px 卡片列宽并左对齐换行，避免不同分组因主题数量不同而拉伸卡片；仅在容器不足一张卡片宽度时收缩以防溢出。
- 参考 VS Code、Nord 与 Rosé Pine 新增三组、六套配色：Code 深空 / 晴昼、Nord 极夜 / 雪原、Rosé 松月 / 晨曦；覆盖通用界面层次、文字、强调色、状态色及终端 ANSI 色。
- 通用设置新增配色入口，终端支持自动搭配及独立选择，终端预览共用主题库；新增主题名称与搜索兼容中英文。
- 为新配色补齐 Mantine 主色及填充控件文字对比度；保留已有默认主题、独立终端选择、自定义文字和背景图片覆盖规则。
- 新增可独立打开、切换中英文和筛选明暗的静态配色预览 `docs/design/paired-color-schemes.html`，从实际色板生成；外观类型与设置导航常量提取至独立模块，原设置导出入口兼容。

### 文件树首屏加载

- 桌面项目文件浏览器读取根目录后立即显示文件树，Git 变更和增删行数在后台补齐；慢查询或 Git 失败不再让目录一直停留在“加载中”。
- 后台 Git 结果校验项目、Worktree/远程上下文和打开代际，切换项目或关闭面板后不回填旧标记；SSH 继续只走远程文件接口，文件预览恢复不再等待 Git。

### 终端信息栏

- 终端区域底部新增可选“终端信息栏”，默认开启；设置 -> 终端信息栏 可整体开关、拖动排序与逐项显隐。颜色跟随终端主题（含背景图、浅色/深色、全屏隐藏）。
- 信息项覆盖今日 Token/费用、Claude/Codex 分源 Token、AI 运行与等待确认计数、当前 Tab AI 信息，以及 CPU、内存、GPU/显存、网络、磁盘读写与应用自身内存；点击等待确认可直接定位到对应终端。
- 悬浮说明改为自绘卡片，不再使用原生 title，并去除与终端区之间的分隔白线。

### 应用内存优化

- 新增应用自身内存项：主进程、WebView2、PTY daemon 与终端子进程分项展示，孤儿进程单独列出且不计入合计。
- 点击优化会先结束可清理的孤儿进程（失去父进程的本应用 WebView2/辅助进程与 conpty 宿主，以及已失联的旧后台服务及其会话），再降低 WebView2 内存目标级别并回收工作集；当前应用进程树、已注册的后台服务及其无 Tab 会话不受影响。

### 模型价格筛选布局

- 修复模型价格页筛选 Tab 的文字和计数换行、各项高度不齐问题；标签按内容宽度保持单行，窄屏支持横向滚动，兼容中英文。

### 项目拖拽图标

- 修复 Codex 等项目拖动排序时预览图标变为普通终端的问题；拖拽预览复用项目与分组的统一图标解析，保留 CLI 品牌、自定义标记与颜色，Worktree 图标保持不变。

### 终端工具侧栏图标

- 终端工具侧栏操作图标由 13–16px 统一放大至 18px，命令模板、后台任务和拖拽预览同步生效；保留现有按钮尺寸、侧栏宽度及交互。

### 版本信息（2026-11-16）

- 桌面应用版本更新为 `1.5.1`，`package.json`、`package-lock.json`、`tauri.conf.json` 与 `Cargo.toml`/`Cargo.lock` 元数据保持一致。

## [V1.5.0] - 2026-11-06

### Web 认证与连接状态可靠性（2026-11-16）

- 修复受管 Web 服务改密码仅写入本机凭据、实际登录仍使用旧密码的问题；启动时同步已有管理员，保留账号 ID、设备配对及会话数据，仅在用户名或密码实际变化时撤销旧浏览器登录和未兑换的手机授权票据。
- 事件清理增加专用索引、分批事务并移出对话读取请求关键路径；认证不再等待活跃时间写入，手机活跃时间按需异步更新且限制并发，权限、有效期与设备范围检查不变。
- Web 设备设置复用现有后台探测结果自动更新连接/配对/掉线状态，不再依赖重复保存；迟到的旧探测不覆盖新状态，后台刷新不覆盖未保存配置，不增加高频轮询。合并主干时沿用主干共享状态来源、重叠查询合并与请求顺序保护，原生事件只触发权威查询。
- Web 配置应用失败恢复原配置及本机密码凭据，凭据长度错误提供中英提示；独立 Web 服务保留环境变量仅首次初始化管理员的行为。

### 状态栏入口恢复（2026-11-11）

- 恢复设置导航中的“状态栏”入口，继续使用已有 Claude/Codex 可视化配置页，并让状态栏设计器采用宽内容布局；保留远程新版设置样式及“命令提示”入口隐藏状态，不改现有配置、安装逻辑或运行能力。

### 子代理新版对话兼容（1.4.4 测试版已验收，2026-11-11 合入）

- 修复 Codex `agent_message` 通信记录被忽略、继承父会话元数据覆盖子代理身份的问题；桌面与经典 Web 恢复可验证来源的任务/回复对话，工具与继承上下文仍默认折叠。
- 大转录尾读与前端裁剪保留有界、白名单化的首条身份，不扩大到全量读取或父会话聚合；字节偏移、增量追加和现有显示预算保持。
- 加密通信正文显示中英文不可读取提示，不把密文当任务原文，不猜测缺失内容；普通终端、Hook 和 Tap 不受影响。

### 首页图标第三版：分层渲染（2026-11-04）

- 参照 SF Symbols 分层渲染重绘首页功能图标：文件夹、文件、图表、分支、CPU、图钉、垃圾桶、铅笔、拼图、运行、实时状态改为实心剪影 + 顶部柔光 + 白色镂空细节，次级部件（分支连线、图层、引脚、滑轨、反向箭头）降低透明度区分主次。
- 布局与分屏图标改为圆角外框 + 实心内嵌区，收起/展开箭头落在剩余区域视觉中心；筛选改为苹果式递减横线，调色板使用四色颜料点，协作入口握手图形重画。
- 复制图标改为继承文字颜色，标题栏“还原”按钮与最小化/最大化/关闭保持一致；警告、停止、同步、筛选、链接等状态图标仍继承 currentColor。
- 高光与终端渐变按实例生成唯一 id，避免多实例串用；新增设计稿 `docs/design/home-icons-apple-v3.html`（由产品代码直接渲染生成）。

### 首页图标多色上线（2026-11-04）

- 按 `docs/design/home-icons-apple-v2.html` 的设计逐枚还原 24 个功能图标：恢复文件夹、文件、终端的渐变填充，补齐历史会话、系统资源、布局、分屏、搜索、刷新等图形，设置改为滑杆、运行改为实心三角、复制改为双卡片、同步云补上箭头。
- 项目文件夹的渐变跟随项目自定义色（`--node-accent`）；终端与文件保持设计稿的固定深色/蓝色造型。警告、勾选、同步、关闭等状态图标仍继承文字颜色，避免破坏状态语义。
- 命令模板入口改用粉色的 ⌘ 图形；品牌、Shell、模型与自定义项目标识仍不参与切换。关闭“精致图标”后完全恢复原有经典图标。
- 侧边栏项目、分组、置顶区和新建分组行的图标统一为 19px（在上一版基础再放大两档）；折叠态、浮出分组与拖拽浮层同步调整，左侧图标容器 22px 不变。
- 侧边栏头部与底部的操作图标统一放大三档：折叠/筛选/新建分组 14→17px，新建 13→16px，统计/设置/协作 14→17px，同步云 14→17px（行内 12→15px）；28px 按钮容器不变。
- CLI 品牌 Logo 由 `CliToolIcon` 统一收进 18 / 24 安全区，与文件夹、终端等功能图形使用同一视觉尺寸；不再按调用场景做 19/15px 尺寸补偿，所有图标按同一尺寸渲染。Kimi 改用单色 Mono 标志，明暗主题下均可见。
- 设计稿新增“AI 标识”区，收录 OpenAI、Claude、Gemini CLI、Copilot、Cursor、Kimi、Qwen、DeepSeek、Zhipu、Grok、OpenCode、Antigravity 共 12 个 Logo，使用与产品完全相同的安全区结构。
- 保留独立 HTML 设计预览作为视觉依据，补充多色与渐变断言测试。

### 首页精致图标（2026-11-04）

- 首页侧栏、项目操作、终端标签、功能工具栏、拖拽预览及窗口布局菜单跟随“精致图标”开关，使用统一双色 SVG；关闭后恢复原有经典图标。
- 模型、CLI 品牌、Shell 标识、自定义项目 emoji/图片保持原样；仅首页默认项目/分组图形参与切换。更新中英文开关说明，复用现有偏好持久化与同步。
- 补充经典样式还原、SVG 参数、侧栏布局切换和品牌隔离测试；桌面实际视觉与语言切换待人工验收。

### 终端状态标记预览（2026-11-04）

- 移除关闭状态标记时预览区的整体半透明效果，避免终端预览与状态颜色蒙灰；关闭时继续禁止编辑。

### 历史来源图标修复（2026-11-04）

- 历史会话设置改用完整的 CLI 品牌图标映射，补齐 Copilot、Antigravity、Cursor 等来源图标；Kimi 使用随主题文字色显示的单色图标，解决浅色背景不可见问题。

### 设置图标精修（2026-11-04）

- 重绘全部 19 个设置分类 SVG：统一圆角底板、柔和色系、顶部高光与细边框，优化小尺寸符号比例与留白，区分供应商、命令提示、Hook 和 SSH 的功能语义。

### 设置页视觉与布局升级（2026-11-04）

- 全部设置页统一采用简约系统设置风格：轻量分组、细分隔、克制的选中描边与阴影，降低导航字重，统一字体层级、表单控件、按钮、菜单及弹窗；继续跟随用户主题和字体设置。
- 通用、终端、侧边栏、快捷键、同步及 Hook 的设置组与设置行统一呈现；主题选项采用浅填充和勾选标记，OSC 52 布尔设置改为开关，保留现有保存逻辑和分类顺序。
- 窗口宽度小于 760px 时切换顶部分类选择器；表单按内容宽度排列，命令模板支持单栏，SSH 编辑行和模型价格表支持窄窗口。保留未保存切换确认、子弹窗 Escape、焦点恢复与工作区背景规则。
- 焦点循环按实际布局可见性过滤控件，避免窄窗口进入设置或使用 Tab 时选中隐藏侧栏；新增初始焦点、正反 Tab、断点切换和无可见控件的回归检查。
- 赞助入口开关移到设置域公开 API，修正侧栏跨功能引用私有模块的架构违规，保持入口隐藏。补充控件主题隔离与设置布局语义的静态渲染检查；实际桌面视觉待人工验收。

### 设置入口调整（2026-11-04）

- 隐藏设置导航中的“命令提示”入口，保留现有命令提示配置与终端提示能力。

### 设置入口调整（2026-11-03）

- 隐藏设置导航中的“状态栏”入口，保留已有状态栏配置与运行能力。

### Codex 启动命令在 cmd 终端出现 `^L`（2026-11-03）

- 修复终端类型为 cmd 时启动 Codex 项目，命令行显示为 `^Lcodex --no-daemon` 的问题。直启 Codex 前用于清屏的 Ctrl+L（`\x0c`）依赖 Shell 行编辑器的清屏绑定，cmd.exe 没有该绑定，会把它回显并拼进命令行；cmd 现改为 `cls & codex ...`，PowerShell、pwsh、Git Bash、WSL 等其余 Shell 保持原有 Ctrl+L 清屏。补充按 Shell 区分的启动输入回归测试。

### 子代理对话视图（2026-11-03）

- 桌面子代理分屏默认使用左右对话气泡，区分有来源证据的主 Agent 指令、子 Agent 回复与最终答复；系统/继承上下文、思考及工具调用/结果默认合组折叠，并可切换执行记录查看。长消息支持展开原文，不修改日志或代理执行。
- 经典 Web 子代理面板共用展示，快照保留旧客户端兼容格式与字节预算；隐藏暂停解析、增量追加、滚动跟随及消息上限不变。旧日志或尾部片段缺少归属证据时明确显示来源未确认，不伪造父子往来；普通终端与 `/tap` 不变。

### 开发启动等待修复（2026-11-01）

- Windows `npm run tauri dev` 在启动 Tauri 前完成 debug 辅助程序预构建，避免长时间冷编译占用 Tauri 的前端就绪等待窗口；独立 `npm run dev` 继续保留既有构建检查，后续由 Cargo 复用缓存。预构建失败立即停止并说明原因。
- Tauri 子进程退出时报告退出码或信号；正常关闭保留最后错误输出，后代进程占住输出管道时限时解除等待，不再表现为终端无响应。内部诊断输出只保留末尾 64 Ki 字符，控制台仍完整转发；不停止用户已有 Vite、安装版或 daemon。

### 内存预算与使用体验（2026-11-01）

- 文件工作区位置比较保留 WSL/Linux 路径大小写，Windows 驱动器根与普通 UNC 继续忽略大小写；阻止迟到重载填入大小写不同目录，模型 URI 对根身份双重编码避免路径层级碰撞。快照采集按尝试来源轮转，防止卡住来源持续饿死正常终端；序列化期间的新输出保留完整 checkpoint 待同步标记。
- 隐藏编辑器延迟 10 秒释放渲染器，按项目/WSL/SSH 根隔离 Monaco 模型并保留光标、撤销与重做；干净无撤销模型缓存限制 8 MiB/12 个。文件正文缓存采用 32 MiB/64 文件预算，保留标签但按需重载，保护活跃文件、dirty、undo 和并发保存，迟到读取不抢回焦点或重新打开已关闭文件。
- 历史普通浏览使用 160 消息分页，消息 parts 仅查询当前页；工具、Diff 和详细趋势在相应视图/完整操作时加载。分页校验源版本与原始行锚点，保留搜索、编辑、收藏、智能标题、继续会话和远程/旧快照兼容；分页失败保留已加载内容且可重试，切换清理旧过程模型引用。
- 周期本地快照直接序列化最多 2000 行，完整 daemon checkpoint 独立按 30 秒频率上传；退出/交接仍强制完整 checkpoint，不以本地尾部替代恢复数据。默认隐藏终端 30 秒回收 WebGL，低内存模式 10 秒，不卸载解析器或改变 PTY ACK/输入协议。
- daemon spool 新增有界稀疏序号/偏移索引，ACK 后缀读取跳过旧前缀；压缩后重建，文件变化或乱序时安全退回顺序读取，索引内存计入治理。修复现有 Web listener 测试缺失安全默认字段导致的全目标检查失败。
- 回放事件缓存增加跨会话 LRU/数量及 16 MiB 字节预算；先加载事件元数据，查看 Diff、回滚和分叉时才读取 patch。独立 patch 缓存限制约 8 MiB、最多两个并发读取并合并重复请求，读取失败显示中英文原因与重试指引，快速切换会话不再被迟到请求覆盖；不删除持久化历史。
- 快照 patch 使用只允许应用数据目录 `replay-snapshots` 内 `.patch` 的专用 4 MiB 读取命令；普通文本预览仍为 1 MiB，并按实际读取字节校验，防止文件在 metadata 检查后增长绕过限额。截断快照禁止作为回滚/分叉依据。
- 系统资源采集及初始化移到单个有界 blocking worker，保留分项缓存；终端工具栏和桌宠共享后台任务单飞查询与轮询，查询失败保留最近成功结果，面板明确显示未知/过期而不是零任务。
- daemon spool 写失败保持有界整帧回放尾部并标记截断，恢复后不拼接丢失点之前的旧前缀；部分追加失败回退到已提交长度。spool 满额按批次回收，ACK 按序号读取有界后缀，checkpoint 增加跨会话独立 128 MiB 预算及拒绝反馈，总治理计入 checkpoint/帧元数据。
- Emoji 数据在首次打开选择器时加载，能力诊断缓存按作用域限制 64 项和约 4 MiB；设置 -> 通用新增“性能与内存”入口，复用现有低内存开关，默认关闭、立即生效，不自动关闭 GPU 或减少终端历史。

### 退出与运行时稳定性（2026-11-01）

- 退出备份的 8 秒等待期限覆盖设置加载；超时后迟到的加载不再启动新的备份。终端快照序列化与 checkpoint 单操作限时 3 秒，整轮采集限时 10 秒；卡住来源不会占住整轮落盘，保留最后成功快照并允许后续重试，不重叠发送未结束的 checkpoint。
- 退出流程记录备份、快照、终端清理与丢弃状态的阶段耗时和结果；必要阶段失败或超时时保留窗口，未结束的操作禁止重复提交，避免误报成功退出或重复关闭。补齐中英文失败提示，后台继续与最小化不关闭运行任务。
- 退出期间暂停周期快照，丢弃前等待既有快照写入；会话读取与写入在原存储入口按 FIFO 排队，避免迟到快照重新写回已清空的工作区。写入失败释放队列，不改变恢复文件格式。
- 普通诊断上下文合并为最新状态，由单个后台写入任务处理；错误报告与终端 daemon 的阻塞控制调用通过有界后台工作线程执行。正常退出与后台标记写入之间增加停止检查，避免迟到写盘重建已删除的运行标记。
- 控制连接失效时真正关闭 TCP，解除 reader 等待与引用保留；会话协调、状态和会话列表查询复用既有串行 daemon 恢复入口，不自动重放输入或创建终端，普通关闭不为关闭而启动 daemon。
- 原生心跳增加 Windows 系统提交内存与当前进程私有提交/工作集采样，记录到运行标记与崩溃事件；不依赖前端资源面板，不读取命令行或终端内容。采样失败与不支持的平台明确记录不可用，不将 RAM 占用或未清洁退出当作已确认 OOM/软件崩溃。

### macOS 终端文本选择（2026-10-29）

- 修复桌面终端在 Codex 等 TUI 开启鼠标上报后，macOS 无法通过 Option 拖动建立文本选区的问题；选中后可沿用 Cmd+C 或右键复制。本地和 SSH 终端共用修复，不修改 SSH Agent。
- 保留普通 TUI 点击、拖动、滚轮及 Windows/Linux 的 Shift 拖选；未开启鼠标上报的 Shell 继续直接拖选。关闭不受支持的点击光标重定位，避免短 Option 手势向 CLI 注入方向键；补充真实 xterm 平台分支、普通/全屏备用缓冲区及快照恢复的选区高亮、文本和鼠标报告回归测试。

### 历史删除完成边界与终端鼠标恢复（2026-10-29）

- 历史源删除与元数据清理成功后立即结束删除状态；自动打开下一条独立加载，慢详情或加载失败不再卡住确认框或误报删除失败。保留整批预检、防重复执行、备份与回滚。
- 历史目录 dirty 时后台刷新索引，前台校验并只读取所选源文件，不再等待无关会话的全文索引更新；缓存详情拒绝已不存在的本地源文件，OpenCode 数据库定位保持原语义。
- 桌面定时与卸载快照完整保存鼠标 tracking 和 DEFAULT/SGR/SGR_PIXELS 编码及显式关闭状态，修复重启/重连后鼠标移动写出 legacy 坐标报文的问题；保留实时鼠标输入、Shift 选择、回放尺寸及 ACK 顺序。
- 旧快照丢失的编码不猜测：仅明确 snapshot/checkpoint 暂停不安全的鼠标跟踪，收到应用新的模式声明后恢复。旧 daemon 仅对与已保存快照精确匹配的字节作兼容；无法匹配的旧会话需关闭后重新打开，不强杀现有 PTY。

### 终端换行设置与回顶快捷键（#293，2026-10-29）

- 终端启用 Kitty 键盘协议协商；设置中选择的 `Shift+Enter`、`Ctrl+Enter`、`Alt+Enter` 在增强协议下统一映射为 composer 的 `Shift+Enter` 换行意图，再由 xterm 原生编码，避免设置被协议绕过。保留 legacy LF、Codex/Grok `ESC + CR` 策略及未匹配组合键的既有规则。
- 配对处理按住重复、松键、设置变化、失焦和 IME 候选确认；窗口与终端已消费的快捷键不再泄漏增强协议松键事件。普通 Enter 与程序化模板提交契约不变。
- 快照与 checkpoint 保留两个缓冲区的 Kitty 标志及完整栈，持久化裁剪到末尾 2000 行时保留有界状态前缀，并兼容鼠标模式/编码恢复；Web/Tap 同步解析协商状态但不回复镜像查询，Web 复制/粘贴不泄漏松键事件，Tap 虚拟按键使用协商后的原生编码。Win32 input 能力本次未开启。
- 新增可修改、可禁用的「跳转到顶部」快捷键，默认 `Ctrl+Home`；仅滚动普通缓冲区保留的终端历史，不向 PTY 发送输入，备用屏导航仍交给 TUI。保留 `Ctrl+End`、翻页及输入回到底部行为，中英文设置说明同步更新。

### Tap 手机阅读与原生终端视口（2026-10-26）

- 手机终端默认使用「文本重排」，长文字与长单词按可见宽度换行；保留原生画面切换，显式选择不因字号、窗口大小或横竖屏变化而被覆盖。直接键入和 CLI 命令菜单临时使用原生画面，退出后恢复阅读选择。
- 修复桌面共享终端行数高于 Web 可见区域时，下半屏与末行被裁剪的问题。原生画面按原网格支持双向滚动，滚轮/触摸可浏览超出区域；跟随时完整显示光标行，手动上滚阅读不被新输出拉回。保留 xterm 历史滚动和桌面尺寸归属，不缩放或重排共享 PTY。
- 字号、软键盘造成的容器高度变化及隐藏后恢复重新布局；阅读层在跟随末尾时保持最后一行可见。仅更新 Tap 前端资源，NSIS 复用上一轮已验证的主程序与辅助程序，不改变桌面端或后端。

### Tap 对话输出性能（2026-10-26）

- Web 对话使用独立、有界的主机增量 JSONL 读取：未变化不重读正文，追加只解析新增内容；保留 Claude/Codex 规范消息、工具、模型上下文与旧页游标，不再先传完整历史详情再裁剪。
- 日志变化通过双向协商的 WebSocket 失效通知唤醒，可见对话约 400ms 合并刷新；5 秒只读 revision 兜底覆盖最后一次终端输出以后才落盘的回复，隐藏/离开停止续租，12 秒租约到期后释放观察器和缓存。旧主机不增加全量读取频率。
- transcript 使用两条有界只读通道，避免慢文件/Git 管理操作堵住输出；其余操作仍保持顺序，原生 PTY、审批、输入、尺寸与光标行为不变。
- 相同消息/轮次复用引用，折叠过程详情首次展开才挂载，保留展开状态、搜索和旧页阅读锚点；隔离验证覆盖半行/UTF-8、截断、绑定变化与晚落盘通知。原生彩色终端的渲染卡顿不归为已修复项。

### PTY daemon 生命周期与终端重连（2026-10-24）

- Windows helper binaries are packaged with per-binary version metadata, so Task Manager shows `cli-manager-daemon` and `cli-manager-web-daemon` instead of indistinguishable `CLI-Manager` entries in local and production builds.

- daemon 优先使用独立的 `cli-manager-daemon` 可执行文件启动，任务管理器中可与 GUI 进程区分；开发环境保留自分流回退路径。
- “不保留任务退出”会停止路由、关闭 daemon 内全部 PTY 会话并请求 daemon 退出，避免后台守护进程残留。
- daemon 控制连接发生 I/O 失败或超时后自动清理失效连接，并在终端端点、创建和 legacy 请求入口串行恢复 daemon，避免无限重连后只能重启应用。

### 命令模板提交兼容性修复（2026-10-24）

- 修复在 Codex 中运行命令模板时，文本和回车被识别为快速粘贴、仅换行而未提交的问题。终端模板面板与全局命令面板共用按目标终端实时协商模式生成的提交输入，回车位于粘贴边界之外，不添加固定延时、重试或 CLI 名称判断。
- 与 xterm 保持一致的换行规范化及粘贴内 ESC 转义；未启用括号粘贴的 Shell 继续使用普通输入，空模板仍只发送回车。终端挂载按会话注册，卸载后拒绝发送；手动键盘、启动命令与 PTY 协议保持不变。补充中英文未就绪提示和输入字节、分屏目标、重新挂载及写入失败回归测试。

### Windows 资源管理器右键打开 CLI-Manager（Issue #291，2026-10-24）

- 安装后在 Windows 资源管理器的文件夹和文件夹空白处右键菜单注册“Open CLI-Manager here / 在此处打开 CLI-Manager”，分别使用 `%1` 与 `%V` 传递目标目录。
- 新增 `--open-terminal <path>` 与 `--open-terminal=<path>` 启动参数；应用未运行时创建普通终端，已运行时通过单实例事件在现有窗口中新建标签页。
- 外部打开沿用默认 Shell，不绑定项目、Worktree 或 Claude/Codex 启动命令；保留中文、空格、盘符根目录和 UNC 路径，并限制待处理请求队列避免异常参数持续堆积。
- 设置 -> 通用新增 Windows 资源管理器右键菜单开关；开发模式也会按该开关实时写入当前用户 HKCU 菜单，非 Windows 平台不显示此选项。

### Windows Explorer context-menu discovery（2026-10-24）

- Explorer registration now writes both the plain shell-verb value and `MUIVerb`, broadcasts a shell-association refresh, and improves discovery of the CLI-Manager entry on Windows 11 while preserving the classic "Show more options" menu.

### cc-connect 集成退役（2026-10-19）

- 移除本机 cc-connect 配置、消息平台授权、桌宠托管菜单、专属 IPC、自启动、状态轮询及托管通知线程；设置的远程连接保留 Web 服务与设备配对。
- 抽离共享 CLI 启动器；Tap 保留 Codex app-server 代理、完整 profile、供应商及 Windows 脚本路径兼容，普通 Hook、SSH 和工作区功能不变。
- 旧托管窗口先备份后排除自动恢复，避免重复执行；不删除历史/凭据/独立安装，保留旧供应商快照引用和 socket 安全迁移兼容。

### Tap Windows 构建兼容（2026-10-19）

- 修复 Tap 对话跳转组件与工具模块仅大小写不同，导致 Windows 上 TypeScript 模块解析冲突、安装包构建失败的问题；组件原样更名并同步生产及测试引用，不改变对话、终端或桌面行为。
- 修复安装包将 Tap 资源平铺、丢失 `assets/` 与 `fonts/` 子目录，导致 `/tap` 页面脚本和样式 404 的问题；资源改为保留层级的目录映射，并补充配置回归与真实 NSIS 解包核验。

### 内置终端输入法修复（2026-10-19）

- 修复豆包输入法「润色」在组词期间补发 `key="Unidentified"` keydown 时，xterm 提前把未润色原文写入 PTY、`compositionend` 又写入润色结果，导致终端保留两份文本的问题；仅在组词期间拦截该按键，Ctrl+C、Esc、Enter 等按键不受影响。

### Web 网络配置与 Tap 项目列表修复（2026-10-17）

- 本机 Web 服务切换网卡、设备连接填写内网 HTTP/WS 地址时，自动展开对应高级设置并显示中英文信任引导；网络信任仍须分别显式开启，保留 HTTPS/TLS 与精确 Origin 校验。
- 修复 Web 服务保存失败、状态刷新/事件及启停覆盖未保存表单的问题；服务与设备保存期间的新编辑不会被迟到回执覆盖。网络信任及 Origin 错误提供本地化说明。
- Tap 侧栏与新建会话列表按桌面分组层级和混合排序展示项目，同名项目显示路径辅助辨识；搜索支持分组、项目路径、会话和工作树分支，保留祖先层级及无会话项目，操作继续使用原始项目/会话 ID。
- Tap 侧栏默认仅展开活跃终端所属项目及祖先分组，其余节点折叠；保留手动展开/收起和搜索临时展开。修复长名称/路径挤压、裁剪项目图标，图标与箭头保持完整尺寸。

### Tap 对话时间轴（2026-10-17）

- 执行过程的工具步骤按工具名称与参数显示摘要（读取、修改、执行、搜索、网页、子任务、计划，含 Codex 命令与补丁）；展开后修改显示 diff、新文件显示新增内容、Codex 补丁按文件分组、命令显示输出与颜色、计划显示任务与状态。参数无法解析（例如被截断）时沿用原有过程卡；仍默认折叠，实时刷新不自动展开。
- 每轮收尾列提供复制（内网 HTTP 没有剪贴板 API 时回退）、完成时刻、用时与本轮 +N −M（无法准确计算时标「约」）；新增跳转点（手机为面板）与对话搜索，搜索命中时临时展开对应步骤。修复读取更早内容失败后阅读位置被拉回旧处的问题。
- 服务端对 `terminal.transcript` 结果设两分钟保留期，连同其 `operation.updated` 事件一起删除（每 30 秒最多清理一次，等待或执行中的操作保留），避免对话页轮询让数据库持续增长。
- 修复 `/clear` 后新会话最长约 60 秒读不到：索引全量扫描后，同一历史根目录下各来源的会话文件缓存一并失效。

### Tap 聊天式阅读与入口修复（2026-10-17）

- Tap 新增 Codex/Claude 工具调用、执行结果及日志明文思考/摘要展示；执行过程与每个详情卡默认折叠，手动展开后实时刷新保持状态，工具输入/输出仅按调用 ID 归组，最终正文保持展开。
- 补齐 Codex 普通工具/输出/摘要和 Claude 纯工具/纯思考消息解析；派生历史缓存版本升级，保留 Diff 对应消息索引。`terminal.transcript` 通过 `includeDetails` 显式请求允许的结构化分块，旧请求仍返回正文；限制分块及响应字节，长输出明确截断并连续分页，不导出系统、未知块或思考加密/签名字段。
- Tap 会话顶部始终显示「对话 / 终端」切换，旧主机不再隐藏对话入口；明确说明更新执行设备上的 CLI-Manager 与 Web 辅助程序后重连。终端「阅读版」改称「文本重排」，与按提问/回复排版的对话视图区分。
- WebSocket 重连后刷新设备能力，支持读取此前错过的主机升级状态；保留手机授权设备范围，设备推送优先于较早的 HTTP 快照，切换账号/设备后丢弃迟到回执。
- 修复重新连接遗漏刚配对/上线设备的问题；登录用户可发现新开发版，手机授权仍限指定设备。设备菜单显示「安装版 / 开发版」及「支持对话 / 仅终端」，避免同名实例选错；发现新设备不会自动切走当前会话。
- 对话正文限制行宽并增加段落留白；Markdown 代码块按主题显示，提供语言标签、复制反馈和折叠按钮，长行仅在代码块内横向滚动。沿用当前原生 CLI 会话、输入、精确绑定及消息分页，中英文同步。

### Tap 对话输入补全（2026-10-17）

- 对话输入框输入 `/` 后，在当前对话页内展开 Codex/Claude 原生命令面板；菜单、已加载 skills、插件命令和 `/mcp` 后续交互直接由运行中的 CLI 提供，不再维护静态候选表或自动切走对话视图。前缀只输入一次，不附加回车；提供方向键、Tab、Esc、Enter 和手机键盘入口，完成或取消后可返回对话。
- 输入 `@` 浏览当前项目/Worktree 文件，支持目录下钻、返回上级及文件名/相对路径搜索；选中后插入文件引用，保留光标前后文本，支持中文与空格路径，不读取或上传文件正文。
- 修复 `@` 将 `file.list/file.search` 操作名误当设备能力名的问题，改为匹配主机实际声明的 `file.management`；修复相同输入再次出现时沿用旧关闭状态和选中项的问题，并隔离旧请求及候选回调。
- 原生面板复用同一 PTY 渲染器和既有权限，不修改持久视图偏好，不迁移 ACP；窄屏可滚动定位原生提示行，保留桌面拥有的终端网格。断线或渲染器不可用时保留草稿且不重试输入。
- 补齐候选确认与消息发送的键盘区分、中文输入法保护、长按回车抑制；文件请求去抖且单请求串行，关闭、断线与切换账号/设备/会话/Worktree 后拒绝迟到结果。候选列表有界，手机面板随软键盘可见高度收缩，中英文及深浅主题同步。

### 可选 Tap Web 工作台（2026-10-16）

- 新增独立 `/tap/` 客户端，经典 Web `/` 保留并提供入口；共用 Cookie 登录、设备授权、注册项目/Worktree 与原生 PTY，构建及打包同时携带两端。
- 新增项目分组会话、最近三终端保留挂载、账号/设备/会话草稿、手机抽屉、深浅外观与中英文。输入法确认不误发，手机 Enter 换行，支持 Shift+Tab、单次 Ctrl/Alt、可取消方向键连发；断线不自动重发输入。
- 桌面拥有终端尺寸时保留原生网格，手机可切纯文本阅读版；保留输出 reset/replay/分片及写入后游标。软键盘平移工作区，抽屉跟随可视视口并管理焦点。
- 新增只读 `terminal.transcript` 能力：主机按精确 PTY/CLI 绑定验证项目、Worktree、来源与 cwd，异步读取后重验，只返回分页 user/assistant 文本；未绑定或不支持时明确提示，输入和权限操作仍走原生终端。另提供现有文件/只读 Git 入口。
- 提交前边界复审补齐关闭确认目标冻结、旧设备回调/迟到 401 隔离、授权取消回放、单终端失败重连不影响其他挂载、手机直接输入退出及输入法 Esc 保护；输出合批与跨终端公平调度、转录 Unicode 截断及可选字体失败均有回归覆盖。
- 界面与交互对齐 Tap-Code：会话顶栏（状态、连接点、`项目 · CLI · 尺寸`、对话/终端切换、⋯ 菜单内字号与二次确认结束）；输入卡“+”菜单、对 Claude/Codex 发 Esc 的中断、圆形发送；键帽只在终端视图显示并在输入时让位；输入卡下一行只显示终端尺寸、项目、Git 分支与 +N −M。新增右侧栏（详情/改动/文件，宽屏停靠）、手机左右边缘滑入与跟手关闭的抽屉、带搜索与 CLI 图标的分组会话栏、无原生下拉框的设置、对话过程回复折叠与“回到最新”。弹层改为不使用 `inert`，避免手机整页重算样式。
- 不新增独立主机、认证库、Hook、消息队列、Web Push、SSH 或自动审批。已验证定向协议、类型、构建及 Chromium fixture；Windows/WSL 真 CLI、原生手机软键盘与安装包仍待实机验收。

### 版本信息（2026-11-06）

- 桌面应用版本更新为 `1.5.0`，同步 npm、Tauri 与 Rust 包及锁文件版本；对应 Git 标签为 `V1.5.0`。

## [V1.4.4] - 2026-10-16

### 版本信息

- 桌面应用版本更新为 `1.4.4`，同步 npm、Tauri 与 Rust 包及锁文件版本；对应 Git 标签为 `V1.4.4`。

### 编辑终端启动命令支持多行输入（2026-10-16）

- 「编辑终端」弹窗「启动命令」由单行输入改为多行输入，保存、重新打开与克隆项目均保留换行。填写 CLI 工具时该字段仍隐藏并在保存时清空。
- 启动终端时多行命令按续行规则拼接为同一条命令：去除未转义的行尾续行符（PowerShell/pwsh 反引号、CMD `^`、Bash 家族反斜杠）、丢弃空行、其余行以单个空格连接。多组 `-L` 的 `ssh` 续行命令可直接多行书写，单行命令行为不变。
- 共享启动准备阶段先拼接命令，再应用 Codex 隔离参数；本地 PTY 格式化兼容旧会话延迟重放。主启动、分屏、恢复、SSH 项目及远端接管保持一致，修复 SSH bootstrap 绕过 PTY 格式化而逐行执行的问题；外部终端与 SSH 主机初始化脚本保持原有处理方式。
- 引号外与内容空白分隔的单个反引号、`^`、反斜杠支持跨 Shell 续行，修复 CMD 项目粘贴 Bash 风格多行 `ssh` 命令时报 `hostname contains invalid characters` 的问题。未知 Shell 只识别独立标记，CMD/PowerShell 路径的尾部反斜杠仍按字面保留。
- 修复 PR #284 审查问题：原生转义符成对出现时完整保留，仅移除奇数串中未配对的末尾符号；保护单引号内容及 CMD 双引号内的字面符号，避免 Bash 字面反斜杠被误删后进入续行等待。修复 Codex 隔离测试缺失拼接依赖，并以实际格式化输出和本地/SSH 启动计划验证行为。

### 终端 emoji 宽度兼容与 Pi 滚动条验证（2026-10-16，Refs #285、#286）

- 桌面与 Web 终端统一使用 Unicode 15 字素簇宽度规则，修复 VS16、ZWJ 家庭组合与肤色 emoji 被拆成错误列数导致的表格、换行和光标错位；保留原始输出、查询应答归属与 PTY 尺寸控制。
- 增加两端统一的 Unicode 11 构建回退；provider 在终端解析输出前安装，覆盖重置、备用屏、序列化回放及分屏 resize。更换构建后需重开终端；字体回退导致的像素溢出仍需单独验证。
- 验证 Pi 全屏自绘滚动条可通过 `fullscreenScrollbar: "always"` 预留末列，应用不自动改写用户 Pi 设置，也不重复增加 xterm 滚动条留白。

### Pi 1.2.0 Hook 运行结束通知修复（2026-10-15）

- Pi Hook 区分主实例和继承环境的子实例，同进程 SDK 子会话也不能替换父 Tab 的会话身份或发送父会话完成提醒；支持会话切换、reload 及单独启用结束模块。
- 在 HTTP bridge 分发之前按实例、运行代际和事件序号拦截重复、迟到及已退役实例的事件，统一保护终端状态、统计绑定、回放、桌面和第三方通知。
- 保留官方 `agent_settled` 收尾语义；取消清理运行状态且不发完成通知，最终错误按失败处理，重试成功不会被中间错误误判。正常 Pi 提示改为“本轮运行已结束 / Run ended”，不推断所有后台任务或业务目标完成。
- 升级后需在 Hook 设置中重装 Pi Hook，并重启或 `/reload` Pi 以加载新扩展；仅升级应用不会替换已运行的扩展。已用隔离的官方 Pi 1.2.0 SDK 验证工具回合、自动重试、压缩、队列与扩展续跑等场景；2026-10-16 用户确认 Hook 修复验证完成。

### MCP 通用表单与平台模板（2026-10-15，Refs #281）

- 按反馈放宽 MCP 环境变量名称建议：支持搜索 Authorization、Cookie、X-Auth-Token 等名称，并补充常用服务密钥变量和请求头；选择建议只填写当前行名称，不改变 env/headers 保存位置。
- 修正新增/删除环境变量或请求头行、Tab 聚焦时自动弹出候选的问题；点击、输入或方向键主动展开，补充常见变量与请求头并支持滚动查看。统一输入框、下拉菜单与动态行分组样式，宽窗口名称/传输并排，窄窗口自动单列。
- MCP 添加/编辑默认使用通用表单，支持 stdio、HTTP、SSE、动态参数/环境变量/请求头、名称补全和 JSON 往返；保留扩展字段、资源身份与未修改的脱敏密钥，拒绝重复键和脱敏值改名。
- 新建时可从下拉框选择通用、百智、魔搭、Smithery、Composio；平台模板只预填可编辑配置，切换清除旧凭据。按最新反馈移除“撤销模板替换”，模板下拉框缩短至 240px，与表单/JSON 切换并排，极窄窗口自动换行。平台账号授权与实际 CLI 联通仍需在目标环境验证。
- 编辑器增加未保存关闭确认、菜单优先 Esc、保存中关闭保护与固定页脚，补齐中英文；设置页忽略长按 Esc 的重复事件，避免弹窗关闭后继续穿透。资源保存继续与列表中的原生 CLI 配置应用分离。

### 终端布局锁定（2026-10-13）

- 锁定按钮跟随终端独立主题，锁定提示及其解锁按钮恢复应用默认通知样式；锁定前后保留完整标签右键菜单，仅切换锁定/解锁文案，菜单项不显示图标。

- 新增终端标签及标签栏空白处右键“锁定终端布局”：锁定后在标签栏末端显示可点击解锁的小锁，不增加常驻工具栏按钮；状态在本机持久化，跨项目生效。
- 锁定时阻止标签排序、跨窗格移动、分屏/取消分屏、Workspan 拆分合并及分隔线缩放；尝试操作时提示已锁定并提供解锁，普通点击切换不提示。保留输入、滚动、重命名、新建和关闭标签；补齐异步分屏中途锁定的资源清理与中英文文案。关联 #278。

### Esc 与设置焦点修复

- 修复主界面终端区域及设置页面点击空白后按 Esc 出现整页焦点边框的问题，保留按钮与输入框的键盘焦点提示。
- 修复“设置 → 远程连接”中已隐藏的抽屉阻止 Esc 退出设置的问题；可见抽屉/弹窗优先处理 Esc，包含零时长关闭，已被子控件消费的 Esc 不再关闭设置。

## [V1.4.3] - 2026-10-09

### 终端与界面内存优化（2026-10-15）

- 终端回答预览只在打开且窗格可见时读取历史；关闭释放回答正文，隐藏停止刷新并废弃迟到结果，重新打开保留有效回答选择、加载最新内容，避免每个终端在 Hook 完成后无条件常驻整份回答。
- 10 秒终端快照改为单飞，慢序列化/上传/落盘不再叠加；退出和远程接管等待必要的最终强制快照。关闭/重挂取消写屏障，旧来源不能覆盖新来源，落盘失败下轮重试。
- 保留回滚行数、完整 daemon checkpoint 和现有恢复尾部；资源诊断补充快照来源/脏计数与字符量。不承诺固定的 WebView2 或整机内存占用。

### 历史索引与后台同步内存优化（2026-10-15）

- 历史索引快照共享只读统计数据，修改使用 copy-on-write，避免全量复制用量事件和趋势；JSON 派生缓存改为流式读写，保持旧格式和失败保护，不清空历史。
- 后台请求日志先按指纹筛选变化文件，再逐文件物化并写入，避免每分钟先复制全部请求事件；保留删除、不可访问来源保护、强制刷新和事务语义。
- 串行化共享索引刷新并在锁内检查缓存，历史文件解析并发上限为 4，控制重复扫描与大文件同时解析的内存峰值。不修改终端回滚行数、WebGL 或用户配置。

### Codex 目录信任持久化补全与 Hook 按钮回归修复（2026-10-15）

- 同名供应商 profile 再生成时保留 Codex 已保存的 `projects.<path>.trust_level`，包含 trusted 与 untrusted；保持精确路径、不同 profile/Home 隔离，不接受供应商注入信任、不自动授权、不复制旧供应商选项。非法既有信任记录拒绝覆盖。
- 恢复侧边栏 Hook 待审核/未完整安装状态点击安装或重装的原行为；完整安装仍打开设置，保留有效配置检测与只读刷新。安装不替代 Codex 的审核。
- `/fast` 已确认为供应商配置问题、状态栏已由用户重新应用配置恢复，本轮不改这两项配置或运行行为。

### Codex profile Hook 信任持久化与有效配置检测（2026-10-15）

- 修复供应商同名 Codex profile 重建覆盖 Codex 已保存 Hook 审核决定的问题；普通启动与远程托管写入共用保留逻辑，只保留该文件已有 `hooks.state`，不从供应商、其他 profile 或公共配置制造信任。损坏文件、写入失败或替换前检测到外部变化时拒绝覆盖。
- 侧边栏与设置页按当前本机终端实际 `--profile` 检查全局加 profile 的有效配置；兼容恢复命令和项目组合 profile，WSL/SSH 不冒用 Windows profile，无选中本机 profile 时检查全局。所有安装/卸载返回使用同一上下文，旧异步结果不覆盖新终端或目录状态。
- 展示有效配置路径、待 Codex 审核原因和中英文检查错误；待审核点击行为已在上述补全中恢复为安装/重装。可见窗口在待审核时每 10 秒只读刷新，隐藏/已有请求时跳过，信任完成后停止轮询；不自动确认、重新启用或改写全局信任。新独立 profile 或变更后的 Hook 定义仍需 Codex 审核。

### 历史批量删除并发修复（2026-10-12）

- 修复批量删除确认连点/Enter 连按重复启动队列，导致“会话已不在列表/删除失败”与另一队列继续删除同时出现的问题；单删和批删共用前端执行锁，重开历史面板也不能绕过。
- 删除过程中显示中英文等待态，禁用确认、取消、列表和右键删除，并阻止遮罩/Escape 关闭运行中的确认。保留真实失效、部分失败及后台父子覆盖、备份和回滚规则；失败诊断进入日志。

### Codex 子代理历史删除修复（2026-10-12）

- 修复本地 Codex 子代理因父会话 ID 存在而无法点击删除的问题；孤立子代理与普通分叉可单独确认删除，不依赖项目目录是否存在或当前列表是否显示父记录。
- Codex 父会话删除按同一历史根中原始 `thread_spawn` 元数据级联明确后代，覆盖不同日期和工作目录；不连带普通分叉、兄弟会话或其他历史根。保留完整目标备份、失败回滚、来源恢复锁与 SSH/只读限制。
- 后台返回实际删除路径，前端据此清理列表、详情、搜索与元数据；批量选择父子记录不再重复删除已覆盖项。增加重复身份、循环关系及不完整元数据盘点的中英文错误说明和 Codex 删除范围确认。

### 数据目录迁移残留端点修复（2026-10-10）

- 修复关闭远程功能后，残留的 `remote-manager/data/run/api.sock` 被误判为符号链接、导致数据目录迁移失败的问题。仅跳过固定应用路径、原生类型确认为套接字且已拒绝连接的运行端点；同名普通文件和目录正常复制，真实链接、目录联接及未知特殊节点仍拒绝。
- 数据目录切换增加 cc-connect 启动、运行、微信扫码授权及并发操作的空闲检查，不自动停止用户任务。活动或状态无法确认的端点仍阻止迁移；继续保留原目录、临时树完整复制后激活与失败回退机制。
- 设置页对迁移链接及端点探测错误提供中英文说明，重启后的失败记录也使用同一映射；不改变终端、供应商、Hook 或数据库结构。

### Codex Hook 修复集成（2026-10-10）

- 合并供应商 Home 状态隔离与只读 Hook 查询修复；保留当前主干的独立 Codex 启动和当前实例回调注入策略。新建终端不查询或自动修复 Hook 安装，待审核/缺模块状态也不回放旧确认或重新启用禁用项，审核仍由 Codex 决定。

### 版本更新

- 桌面应用版本升级为 V1.4.3，npm、Tauri、Rust 包元数据及对应锁文件同步更新。

### Codex 多终端 Hook 归属修复

- 修复新版 Codex 多个终端共用后台 app-server、继承首个终端 Hook 身份，导致其他终端的运行状态、异步提问通知和点击跳转串到首个终端的问题。
- 应用自动启动 Codex 时按次传入 `--no-daemon`，同时禁止启动和复用共享服务，覆盖本地、WSL、SSH、新建、分屏和历史恢复；保留供应商参数及显式远端连接。此策略要求 Codex 支持该开关；手工输入或自定义脚本启动时需自行传入。
- 修复开发版从正式版终端启动后，因 Hook 安装路径不同而跳过当前实例回调地址注入，导致通知仍发到正式版的问题。桥接启用时，新终端使用当前实例的端口与令牌，不再依赖安装健康状态，也不因创建终端重写共享 Hook 配置。更新后需新建终端，旧 PTY 的环境不会热更新。
- 修复 Hook 已正确绑定的新 Codex 会话因等待全量历史索引而长期显示消息、Token、模型空值的问题。精确会话查询直接定位当前来源根中的 rollout，并校验会话 ID 与项目范围；不等待 catalog 重建，也不借用其他终端的数据。

### WSL Agent 能力诊断发行版身份修复

- 修复 WSL 终端中实时统计面板报 `agent_capability_wsl_distro_required`：新建 WSL 终端通过 `WSLENV` 将 guest 的 `WSL_DISTRO_NAME` 单向传回 Windows Hook 进程，保留其他环境转发项，避免 Windows 路径项目丢失发行版身份。
- 补齐 Pi 与 OpenCode 原生 Hook 的发行版上报；继续使用当前会话的真实身份和 Linux cwd，不猜测默认发行版或扫描宿主机配置。
- 修复旧 Hook 未上报发行版时，即使已找到 Ubuntu 等 WSL 中的精确会话记录，能力诊断仍报缺少发行版的问题。诊断补用同一 Agent、同一会话历史文件的 WSL 来源，支持扩展 UNC 路径；保留当前项目/Worktree cwd，拒绝借用其他会话信息。
- 更新后需完全退出旧应用及后台终端进程，再启动新版并新建 WSL 终端；已有 Pi/OpenCode 托管插件需重新安装并加载，新元数据不会热更新到旧进程。

## [V1.4.2] - 2026-10-08

### Codex Home 状态归属与 Hook 信任修复（2026-10-10）

- 修复供应商和公共配置中的旧 Hook 信任、模型提示/迁移确认、Windows 引导确认及项目信任记录进入运行 profile 的问题；与状态栏使用统一的来源清理规则，目标 Home 的确认、禁用和空设置保持不变。旧供应商快照与代理读取旧受管 profile 同样清理，不删除原始配置或修改用户命名 profile。
- Codex Hook 状态查询不再自动信任、重新启用或改写配置；重复托管状态块只在明确安装时去重。CC Switch 兼容同步只复制已保存且匹配当前定义的信任并保留禁用状态（包括没有或过期哈希时只保留禁用决定），不凭空计算后信任。实际新建/改变的 Hook 仍由 Codex 要求审核。
- 完整安装但待审核的 Codex 终端仍准备通知桥接环境，保证本次确认后可继续使用；不绕过审核、不启用被禁用的 Hook。完整运行参数、Hook 定义、MCP/Skills、权限沙箱和其他偏好继续传递，升级后需新建终端进程。

### Codex 状态栏配置优先级修复（2026-10-09）

- 修复完整供应商配置传递后，供应商中遗留的 `tui.status_line` 覆盖状态栏设置页选择的问题。全局应用保留目标 Codex Home 的状态栏设置（包括空数组），供应商及项目组合 profile 不再携带该根级字段，统一继承各自 Home 的设置。
- 旧供应商快照在读取时遵守同样的字段归属；不删除供应商原始文档，不影响主题、通知及其他运行配置，也不改写显式用户命名 profile。升级后需新建终端进程；已运行或从 daemon 重新连接的进程不会自动重载配置。本轮不包含模型列表超时修复。

### 历史会话删除来源补齐

- 修复 Pi、Gemini CLI、GitHub Copilot CLI、Antigravity、Kiro、Cursor、Cline 能读取却无法删除历史会话的问题；删除经过来源、项目和路径校验的所选原始转录，保留其他会话、旁文件及第三方共享索引/数据库。
- 对齐前后端十二种历史来源的删除能力表与单条/批量入口；批量执行前统一预检，保留真实失败及部分成功计数，SSH/只读与子代理限制、收藏快照语义和中英文提示一致，前端仅清理实际删除的会话状态。
- Cline 删除校验支持已有多个合法根；文件备份改为独占分配变更目录，避免同名会话在同毫秒备份时覆盖清单，保留旧备份格式及既有来源的删除/回滚行为。

### Scoop Git Bash 检测修复

- 修复 Scoop 安装的 Git Bash 显示未检测到的问题；统一解析层支持 Scoop shims、默认/自定义/全局安装根以及 Git/cmd 等 PATH 布局，设置扫描、图标与内外部终端共用结果。
- 保留原默认安装与传统 PATH 优先级，不修改用户 PATH；新增候选校验 Git for Windows 布局，避免误选 WSL 或任意同名 bash.exe。安装版需重新构建并更新后生效。

### Skills 受限扫描的浅层兄弟条目漏检修复

- 修复无关深层普通文件触发扫描深度错误，以及单个过深目录中断整个缓存根、遗漏其他浅层 Skill 的问题；目录深度截断后继续受限的兄弟扫描，确实不完整时仍显示原有警告。
- 保留最大深度 8、最多 500 条与目录链接不递归约束，增加每根最多检查 10,000 条路径的工作预算；WSL 扫描同步保留已发现条目和截断状态，不修改原生插件缓存或凭据。
- 修复扫描期间文件或目录被删除、替换时丢失整个 WSL 根目录结果的问题；本机同步跳过失效候选项并继续兄弟扫描，权限等真实访问错误仍明确保留。
- 优化大目录盘点：本机与 WSL 在打开目录、推进迭代器前检查预算，达到上限后保留已发现结果并报告不完整；WSL 使用惰性枚举、复用普通文件类型信息，目录遍历前复查链接类型，避免完整目录列表和重复路径查询的开销。

### DeepSeek Harness TUI 合并兼容

- 合入 V1.4.2 的 Worktree 冲突工作区与历史标题修复；解决项目中英文翻译的相邻新增冲突，完整保留 DSH TUI 校验文案及 Worktree 文案，原生 `dsh-tui` 启动与恢复行为保持兼容。

### DeepSeek Harness TUI 配置统一

- 移除新建、修改和克隆项目中的 DSH 专属“高级选项”、源码目录选择和切换按钮，仅使用其他 CLI 同样的工具、参数、Shell、启动命令及环境变量字段；默认入口仍为 `dsh-tui`。
- 清理对应中英文界面文案；旧项目已有的源码环境变量和自定义启动命令保留兼容，不自动改写用户配置。
- 正常安装版实际直接执行 `dsh-tui`/`dst`，不再追加管理器 bridge patch、React preload 或清理恢复变量的 Shell 脚本；沿用原生参数和用户环境，已有明确 ID 的恢复仍支持。移除旧管理器缓存 overlay，保留用户 patch 与 prompt 字面参数。
- 修复管理器 React 兼容层破坏普通安装 profile 的依赖闭包、触发 `useRef` 空值及退出码 1 的问题；该兼容层仅保留给旧直接宿主命令的外部源码链接。正常启动预检不再要求私有 Channel registry 或限定 TUI 0.12.x；默认新会话 ID 由 TUI 自行管理，不再自动采集到管理器。

### DeepSeek Harness TUI

- 无项目 TUI 会话保存到侧边栏时保留其启动环境，避免自定义 `DSH_HOME`/PATH 丢失；含 Shell 串联、管道或重定向的自定义脚本不进入单命令适配，避免误提取后续命令的恢复参数，引号内字面内容保持原样。

- 安装版默认启动入口简化为 `dsh-tui`，项目配置和保存的启动命令不再展开宿主 profile 参数；会话 bridge 仅在执行时由管理器自动追加，保留旧宿主命令和源码调试入口，并提示缺失的 TUI 启动器。
- 修复全局 DSH 宿主与 profile 链接本地 TUI 时混用两份 React、终端空白的问题；仅在本机 TUI 启动期间将 React 依赖对齐到实际宿主 bundle，保留用户 Node 参数，退出后恢复原环境，保存的命令仍为简洁的 TUI 入口。
- 修复 Windows 终端刷新 PATH 时打散 Conda 已激活目录，导致 PowerShell 再次初始化后误删 npm 路径、无法识别 `dsh`/`dsh-tui` 的问题；保留父进程 PATH 顺序并追加新安装目录，项目显式 PATH 仍整值覆盖。
- 项目常规配置与其他 CLI 统一：源码调试入口移动到环境变量之后的“高级选项”，默认收起；已有源码配置在编辑/克隆时展开并提示当前启动方式，WSL/SSH 无源码配置时不显示该入口。
- DeepSeek Harness 统一通过官方宿主的 `dsh-tui` profile 加载 dsh-TUI 插件，在 CLI-Manager 内嵌终端交互；移除 Web profile、端口、浏览器按钮与 Web readiness 跟踪。旧 `dsh` 项目的默认启动入口迁移为 TUI，明确的 Web 参数或非 TUI 自定义命令会提示修正。
- 保留本机已构建的官方宿主源码入口和项目/Worktree cwd；原生项目默认保存与启动时只读检查宿主、依赖和已挂载插件，不要求 Web 构建产物，不自动安装、构建或改写用户 profile。
- 原生 TUI 通过限定 `dsh-TUI 0.12.x` 的只读 Channel registry bridge 上报真实前台会话 UUID，按 PTY/Tab 独立保存，用于重启恢复和侧边栏继续入口；明确的 `--resume <UUID>` 转为插件环境变量，不使用共享最近会话指针。存活 daemon 继续 attach，身份未知时新建会话。
- Bridge 仅启动时写入管理器内容寻址缓存；追加命令 overlay，不修改用户插件/profile。WSL/SSH 使用各自的宿主和 profile，不执行本机 profile 校验或注入本机 bridge；明确会话 ID 可以传递，guest 新会话暂不自动捕获身份。WSL 保留已有 WSLENV 并转发 DSH 恢复、home 和 Node 模式变量。
- DSH 与插件继续管理对话存储、模型和自身插件配置；本次不新增 CLI-Manager 历史/Token 统计、供应商、Hook 完成通知或 MCP/Skills 扩展适配。管理器 bridge 使用版本限定的内部只读接口，并非上游公开稳定契约。

### 项目 CLI 工具选项

- 新增官方 ZCode CLI 类别与智谱图标，新建、编辑和克隆项目可选择 `ZCode`；默认命令为 `zcode`，复用现有项目参数、Shell 和环境配置。该选项追加在现有工具之后；本次仅增加类别，不包含 ZCode 历史、统计、Hook 或原生会话恢复适配。
- 新建、编辑和克隆项目的 CLI 工具列表优先显示 `claude`、`codex`、`pi`、`grok`、`dsh-tui`，其余工具保持原有相对顺序；移除 `goose`、`amp`、`aider`、`crush` 预设选项，保留已有项目的工具识别与自定义命令输入。

### 项目右键菜单图标修正（2026-10-08）

- 项目与 Worktree 右键菜单的“MCP 与 Skills”改用与设置页一致的拼图图标，与“修改”的齿轮图标区分。

### Codex 提问与 Tab 切换快捷键冲突修复（2026-10-08）

- 修复 Tab 切换设为 Shift + 左/右方向键时，全局快捷键先于终端处理并误切标签的问题。终端内该组合键优先交给 Codex 原生提问操作或普通 Shell 输入选区，逐项录制的相同全局组合键也遵守此优先级；终端外保留原绑定，终端内可选 Alt/Ctrl 切换标签。
- 设置页中英文同步说明 Shift 方向键的终端内用途与终端外切 Tab 范围；新增全局捕获与 xterm 联动回归，覆盖单/多会话、空输入/草稿及其他修饰键。

### Worktree 合并恢复与冲突解决（验收中）

- 移除主检出恢复模块中无调用的旧 `inspect` 入口，消除 Rust 编译的未使用函数告警；恢复检查继续由现有 `probe/recheck` 入口处理。
- 清理已被 Monaco 三栏替代且无调用方的旧冲突 Diff 行组件与独立结果输入框，以及 issue 调研临时缓存；保留设计原型和回归夹具。关联 #271、#269。
- 修复接受一侧后“已处理 / 未解决”同时出现的状态歧义：按 JetBrains 式流程实时统计当前文件已解决的冲突块，全部选择后显示“冲突已解决”和“已解决 · 待应用”，仍可继续编辑；点击醒目的“应用结果”才写入并暂存文件，全局进度明确为已应用文件数。保存或应用失败保留草稿及错误，不提前增加文件进度；中英文同步。
- 修复窄工作区下三栏固定最小宽度导致 Worktree 栏溢出：三栏随容器宽度收缩，长代码仅在各自编辑器内滚动，窄栏标题与操作自动适配。新增两条可拖拽分隔线，支持键盘调整、双击/Enter 恢复等宽；本次冲突工作区内跨块/文件保留比例，失焦、取消、隐藏及容器尺寸变化安全结束拖动。列宽边界和独立浏览器布局/交互测试、类型及严格架构检查通过；真实 Monaco/WebView2 操作仍待验收。
- 按 `docs/design/gitmerge/` 原型重排冲突面板：紧凑标题/分支/进度栏、跨文件栏的导航与整取工具栏、带图标和状态的文件列表、等宽三栏及中央冲突操作条；支持在结果栏直接接受左侧或右侧，底部展示真实文件进度与保存/中止/合并操作。配色继续跟随终端主题，使用红/绿来源高亮与可编辑状态徽章，中英文同步；保留草稿、分页、编辑器和合并语义，不添加原型中尚未实现的智能合入/忽略空白等控制，实际视觉效果待用户验收。
- 修正冲突工作区接入方式：删除额外的“终端工作区 / 解决冲突”外层标签栏，在原有终端/文件标签模型中新增 `worktree-conflict` 类别，保留原终端、分屏及默认空状态。冲突标签不创建或关闭 PTY，也不写入终端恢复记录；全局草稿宿主只负责生命周期，内容停靠于原生标签，切换标签不重建 Monaco。原生关闭先保存草稿，失败保留标签；Esc 不关闭，保存返回与提交仍接原完成流程。仅做静态与架构检查，不编译、不启动；实际切换、关闭和合并待用户验证。
- 精简冲突工作区顶部：标题与帮助入口、分支方向与状态分层展示，长篇操作说明默认收起到“使用帮助”；文件路径和短标签按钮合并为紧凑工具栏，完整分支名与操作说明悬停可见，窄窗口自动换行。同步中英文文案，错误与危险操作确认保持显式展示，不改变草稿、暂存或合并逻辑；未编译或启动，视觉待用户验收。
- 冲突工作区改用 Monaco 三栏代码编辑器：目标原文只读、中央合并结果直接编辑、Worktree 原文只读，移除下方输入框和“手动编辑”按钮。可复制两侧任意行组合，支持撤销/重做及未处理冲突导航，未操作的预览不自动确认。复用现有依赖并延迟加载，每次只挂载当前块的三个模型，切块/关闭释放；大块关闭语法高亮，保留 300ms 草稿防抖和逐文件确认/显式提交合并流程。本轮未编译或启动，交互与性能待用户验收。
- 冲突入口改为醒目的主操作，打开后自动准备隔离合并并加载首个未解决文件；增加左右内容选择与逐文件确认指引，确认后选中当前页下一个冲突。全部解决后可明确“提交并合并到目标分支”，先提交隔离解决结果，再通过原有恢复与安全检查执行目标合并；保存返回不触发合并，清理仍需单独确认。本轮不编译、不启动应用，原生交互待用户验收。
- 普通/强制合并检查 abort、原分支与 stash 恢复结果；主检出恢复日志跨弹窗保留，未确认恢复时阻断暂存、提交、合并及清理，并提供只读重检和带现场校验的明确确认入口。
- Worktree 完成弹窗增加限高滚动正文、固定操作区与中英文恢复说明；恢复检查采用单飞、上下文隔离，关闭后不继续轮询。失效 Worktree 清理仅针对当前登记，不再全局 prune。
- 接入 11 个隔离冲突会话 IPC：固定 OID/登记校验、分页和按需详情、草稿 CAS、精确文件暂存、专用双父提交、受管中止及显式释放。完整索引基线和解决凭据拒绝外部 stage-all 绕过；不自动接管外部合并、不强制 reset、不自动清理 Worktree。
- 新增原生标签中的冲突工作区：目标分支在左、Worktree 在右、中央为合并结果，支持逐块取左/右/两侧、直接编辑、整取一侧以及缺失侧删除；文件列表虚拟化，代码由当前块的 Monaco 视口渲染，各栏独立滚动。草稿保持 BOM、CRLF 与末尾换行，混合换行文件禁用手工编辑。
- 冲突行模型、列宽和换行分析移至可终止 Worker；仅草稿更新时复用同一源内容模型，避免自动保存后的重复全文件扫描。解析失败可重试，切文件/关闭/超时释放 Worker，不回填过期结果。此前双栏渲染器的 Edge 5 冷 / 20 暖交互与内存采样已通过；该证据不覆盖本轮 Monaco 三栏，也不替代原生 Git/WebView2 验收。
- 优化大仓库单文件详情：读取前后仍强制刷新磁盘索引，但仅提取当前路径的阶段，避免两次构建全仓库路径/OID Map；精确路径校验、外部暂存检测及写入/提交的完整索引门禁保持不变。保留 64,887 文件初测超时证据，修复后单独复测，不放宽性能预算。
- 完成弹窗与工作区采用先卸载后交接焦点；保存返回保留提交说明，原入口已移除时回到主界面，项目或 Worktree 身份变化时拒绝恢复旧操作。功能已接入，原生 WebView2 和完整性能矩阵仍在验收，不宣称全部场景通过。

### 历史会话智能命名

- 修复 Anthropic 协议供应商生成标题失败：结束原因不再按白名单校验，截断（`max_tokens`/`length`/`incomplete`）及中继返回的未知结束原因不再丢弃可用标题，仅工具调用、拒答、内容过滤与提供方失败判定为不可用；输出上限由 64 提升到 256，降低中继模型回答被截断的概率。
- Anthropic 协议请求的认证头改为按供应商密钥字段选择：`ANTHROPIC_API_KEY` 使用 `x-api-key`，`ANTHROPIC_AUTH_TOKEN` 使用 `Authorization: Bearer`，与路由代理和模型探测保持一致。
- 设置-会话历史 的标题 Provider 下拉按 Claude / Codex / Grok Build 分组展示，选项文案改为「供应商 · 模型 · 协议」；就绪列表新增实际请求协议，由后端统一解析协议别名与默认值。

## [V1.4.1] - 2026-09-23

### Codex 供应商配置传递修复（2026-10-08）

- 修复全局应用与本机项目/Worktree profile 只复制模型和连接字段、遗漏推理强度、服务等级、指令文件、上下文、features 及其他非凭据 TOML 配置的问题；来源显式值优先，未声明的真实 Home 设置继续继承，普通表和内联表均保留无关子项。
- 项目 MCP/Skills 组合 profile 从同一次启动快照读取完整供应商配置，按结构覆盖冲突值，避免二次裁剪和重复 TOML 键；本机组合文件不可用时保留供应商 profile 再追加扩展参数。旧快照、WSL 与手工指定其他 profile 保持既有兼容路径。
- 新传递字段沿用凭据清理边界，供应商认证仍通过独立 auth/子进程环境注入，不改动现有终端。此修复不包含模型目录请求超时，也不保证当前 Codex 版本支持任意自定义配置项。

### Codex 排队提问快捷键修复（2026-09-30）

- 修复桌面终端把 Codex 的 Shift+左/右方向键拦截为本地输入选区，导致排队提问无法打开的问题；识别到 Codex 会话时保留原始修饰键交给 xterm 编码，空输入和已有草稿均生效，普通 Shell 保留原选区逻辑。

### Web Git 只读浏览与目录缓存（2026-09-29）

- Web Git 展示对齐桌面端：历史改为独立宽幅三栏工作区（本地/远程分支、提交图与紧凑表格、提交文件详情），文件差异独立弹窗展示左右对比、行号及红绿变更色；手机全屏逐级查看，默认统一 Diff，支持切换左右对比。复用桌面解析与提交图算法，大差异后台解析、按 Hunk 虚拟渲染，保留只读边界与桌面功能。
- Web 右侧增加“文件 / Git”，Git 提供“变更 / 历史”：项目及 Worktree 内仓库选择、已暂存/未暂存/未跟踪列表、完整文本差异预览、50 条分页提交搜索、提交详情及重命名历史差异。电脑复用可调宽三栏，手机复用抽屉；不新增提交、推送或回滚操作。
- Web 服务与桌面桥接新增只读历史查询；仓库只传相对路径，主机枚举并重新校验 canonical 范围，限制结果大小；SSH、离线、二进制和版本不兼容有中英文提示，旧写操作仍要求确认。
- 文件目录缓存保持 30 秒新鲜期，保留期延至 10 分钟；已有内容后台更新不再显示目录转圈，失败保留内容并提示。悬停/聚焦触发空闲时的有限目录预取，不递归扫描，不改变桌面文件与 Git 功能。

### 供应商原始配置文档

- 修复 Codex/Grok Build 供应商原始文档将 `model_auto_compact_token_limit`、`api_key_model_discovery` 等普通选项误识别为密钥的问题；原始文档与生效投影复用凭据识别规则，仍保护真正 API 密钥及非标准私钥字段。

### Agent 能力隐藏 MCP 健康状态展示

- 侧边栏「实时统计 → Agent 能力」卡片不再展示 MCP 的正常/异常/健康未知分布；详情弹窗的 MCP 行不再显示健康徽章与“无可验证证据”说明，MCP 过滤器同步移除三个健康选项。探测不到 MCP 健康状态时不再把“健康未知”当作结论展示。
- 仅隐藏前端展示：MCP 激活/禁用徽章、Skills 状态、刷新与深度检查、会话 ID、采集时间、证据时间与错误码全部保留；后端诊断、证据合并与快照字段不变，i18n 文案保留，需要时可按原样恢复渲染。

### Hook 通知文案跟随界面语言

- 修复中文界面下 Hook 通知仍显示英文的问题：通知标题原先由后端硬编码为英文并经 IPC 透传，现改由前端按 CLI 来源与事件生成；"Claude is waiting for your input"、"需要授权使用 X" 等上游 CLI 的固定英文文案映射为本地化文案，未识别的上游原文保持原样。
- 应用内 toast 与系统通知共用同一套文案，系统通知的详情后缀同步去英文；Claude、Codex、Pi、Grok、OpenCode 一致，Kimi 行为不变。
- 已安装的旧版远端/SSH Hook 客户端仍会带回英文标题，前端一律不再渲染该字段。

### Web 三栏布局与文件树

- 优化 Web 目录展开等待：复用 WebSocket 操作完成通知直接交付结果，轮询仅作断线/漏通知兜底；通知先于 HTTP 返回、请求取消与旧连接回调均按请求身份隔离。
- 文件目录采用按设备、项目、Worktree 和工作目录隔离的限量内存缓存，短期重开侧栏/切回项目可直接复用；过期目录后台刷新，手动刷新、重连、设备离线与退出登录正确失效。
- 目录改为独立加载与错误重试，合并同目录重复请求、最多并行读取两个目录；慢目录不再禁用整棵树，保留 150ms 延迟加载图标及中英文反馈。
- 电脑端项目、终端、文件栏改为正常占位的三栏布局，取消按画布空白自动显隐及覆盖式停靠；左右侧栏可拖动调宽并记忆，窗口缩小时保留终端可用空间。
- 文件树采用桌面端 Material 图标、紧凑项目标题、选中态和按需展开搜索；手机保留抽屉并加大触摸行高，去除重复标题。
- 修复 Web 文件树首次展开目录仍需等待桌面端固定轮询的问题：收到后端操作事件后立即领取任务，事件突发或执行中到达时合并补跑，保留 1 秒兜底轮询；快速目录读取不再闪烁加载图标。
- 保留共享终端的既有尺寸归属规则，终端/子代理切换不因侧栏调整而重新挂载；不修改桌面功能。

### Web 共享终端初始布局

- 修复桌面端改变共享终端行列后，Web 端在没有新输出时仍沿用旧网格、必须等模型输出才恢复的问题；桌面可见视口的行列变化现在通过既有状态链路主动、去重同步。
- 删除旧的“显示区域宽度/高度”半成品配置，历史浏览器配置自动忽略旧区域限制，终端始终占满当前工作区；保留字号与适合宽度控制，不改变桌面端尺寸归属。

### Web 配对与监听地址

- 修复监听端口变化后自动生成的浏览器来源仍停留在旧端口；自定义域名、反向代理地址及全网卡来源保持不变。
- 配对码到期后由桌面内置连接和守护进程连接共同清理，设置页按到期时间自动刷新；Web 端明确提示浏览器来源不匹配。

### Web 终端滚动与项目侧栏

- 修复切换模型菜单时终端横向自动跳动：Enter、方向键等操作取消输入跟随，仅文字编辑在输出解析完成且光标可见时自动定位。
- 电脑端 Web 项目侧栏支持折叠/展开并记住浏览器偏好，收起后保留顶部展开入口，手机继续使用项目抽屉；兼容右侧设备详情面板。

### Web 项目文件侧栏

- 右侧文件栏按空余空间在 200–300px 之间自适应，保留滚动条间距与展开缓冲区；显示设置及滚到底部按钮同步避让实际栏宽。
- 修复右侧空白未出现侧栏：依据真实文字画布判断，而非铺满容器的终端外框；纵向滚动不再阻止停靠，横向溢出时仍使用抽屉，保留滚动条。
- 打开文件按钮在空间充足时直接显示停靠侧栏；目录操作短时快速轮询并在长任务退避，已加载的目录在读取时仍可展开/折叠，大目录分批显示避免浏览器一次渲染大量节点。
- 用只读项目文件浏览替换旧管理弹窗，提供懒加载目录树、文件名搜索及文本/图片预览，跟随当前终端项目和 Worktree。
- 电脑端仅在终端画布外有足够空白时停靠；手机、窄屏和子代理分屏使用抽屉，不改变终端尺寸和桌面功能。
- 复用现有鉴权与只读文件接口，保留图片上传、项目右键菜单和公共操作通道；切换项目或关闭时取消旧请求，中英文同步。

### Web 图片上传提示

- 移除图片上传成功后的额外文字浮层，中英文同步；保留上传中及失败反馈，终端图片标记和上传流程不变。

### 子 Agent 转录窗口

- 修复「无故开启一个没有数据的子 Agent 转录窗口」：面板不再由生命周期事件直接创建，而是先登记并订阅，等首批转录内容（文件落盘或读到完整行）到达才分屏；只发停止事件、从不写转录文件的 CLI 内部 agent 不会再弹出空窗口。
- `SubagentStop` 不再新建面板，只收尾已有面板；派生订阅失败改为转入生命周期重试，不再当作成功而留下无内容源的降级面板。
- 后端 `subagent_transcript_subscribe` 新增 `exists` 字段，用于区分「子 Agent 已启动、转录还没落盘」与「该文件不会出现」；未落地的登记在子 Agent 结束、父 Tab 关闭或取消分屏、或超过 60 秒仍未产生内容时被丢弃，并同步停掉重试与后端 tail。

### Web 共享终端显示

- 所有标签统一为实际字号、加减按钮与“适合宽度”，移除随尺寸控制方变化的适配下拉框；默认按宽度缩小，避免将短终端放大成巨字，旧完整显示迁移到适合宽度。
- 保留共享 PTY 与桌面尺寸优先规则，桌面正在显示会话时网页调整不改变桌面行列；字号支持 1–36px，放大后沿用横向滑动。
- 输入后短暂跟随光标并将其移入可见区域；手动滑动/选择、切换标签时取消跟随，避免持续输出打断历史查看。

### 架构规范整改

- 清理 38 项架构违规：整理超长行，抽取侧栏布局生命周期及 Web daemon URL 校验模块，将 Web 管理业务归回功能域，公共帧类型和 OSC 终止符解析统一归属 shared。
- 保持原有业务入口、权限校验与传输协议，严格架构检查达到零违规；补充侧栏拖拽、折叠和视口恢复回归测试，同步测试引用入口。

### Web 终端适配与缩放

- 修正字号与固定网格耦合：Web 控制尺寸时按真实可用区域和所选 8–36px 字号重排行列，调字号不缩放外层窗口；手机工具栏占用空间不再计入 PTY 可用高度。
- 桌面控制尺寸时保留独立镜像适配；区分中英文自适应/镜像说明，保留镜像偏好；输出回放完成后重排、按目标行列去重 resize，隐藏标签不主动调整尺寸。
- 自动适配模式下调节显示大小不再切换到手动字号；适合宽度/完整显示先适配再应用 25%–300% 缩放，手动模式保留 8–36px 字号。
- 滑块、加减按钮和 Ctrl+滚轮遵循同一模式规则，显示实际字号；旧浏览器设置默认补齐 100% 缩放，不改变终端行列协议。

### Web 终端剪贴板快捷键

- Web 终端 Ctrl+V 交由浏览器粘贴文字，图片沿用上传链路；选中文字时 Ctrl+C 复制，无选区时仍中断命令，避免误触发 CLI 的图片粘贴操作。

### 桌面文件菜单与 Codex 异步提问

- 桌面文件树复制／剪切同步写入 Windows 系统文件剪贴板（CF_HDROP 与复制／移动效果），可在应用内或资源管理器粘贴；保留项目代际和系统剪贴板变更校验，写入失败明确提示只保留应用内副本。WSL 项目不伪造本地文件路径。
- 右键菜单与 Ctrl+C／Ctrl+X 共用复制入口及中英文反馈；新增 Windows Unicode 路径编码与文件菜单链路测试。
- Codex Attention Hook 的 PreToolUse 匹配器同时覆盖 `request_user_input` 和 `request_user_input_async`，本机/WSL/SSH 安装、状态检查与通知识别保持一致；特殊异步工具是否触发 Hook 仍需实际 Codex 会话验证。
- Codex 内建 TUI 的 Ctrl+A／Z／Y 与鼠标点击定位暂不改动：尚无可靠的草稿状态/编辑协议，避免方向键模拟或隐藏光标导致重复输入和闪跳。
- 修复 Windows 资源管理器跨盘粘贴“剪切”文件后源文件仍在：剪切改用支持粘贴完成反馈的 Shell 数据对象，只有目标报告移动成功才由系统完成源文件删除；系统剪贴板不可用时仍保留应用内剪切。
- Codex 会话使用 xterm 默认渲染器，避免 WebGL 下输入与输出时的光标闪烁；其他终端保留现有 WebGL 加速，Codex 运行时光标隐藏开关仍由用户决定。

### 本地打包提速

- 本地打包关闭 LTO、采用优化级别 2 和 16 个代码生成单元，开启增量编译；使用独立 `target/local` 缓存，正式发布仍保留原有优化和签名设置。
- 沿用 `npm run tauri:build:local`，参数与失败退出码继续传递，保留完整前端构建和安装包资源；新参数从下一次打包生效。

### 跨平台终端图片粘贴

- 本机及 WSL 终端图片附件上限提高到 20 MiB、4000 万像素；截图在后端校验并转为 PNG，必要时按比例缩小到附件字节上限，避免原始像素通过 WebView 大量复制。
- Windows 支持 PNG 与 DIB/DIBV5 多格式回退，修复带内嵌位掩码的 DIB 像素偏移兼容；macOS 补齐 PNG、TIFF、JPEG 原生图片和 Finder 文件 URL 读取。
- 补齐空 MIME、仅 files 列表的图片识别，保存前校验真实内容；快捷键和右键共用原生读取，剪贴板忙、读取失败、超限明确提示。SSH 沿用 20 MiB 通用上传，旧 Agent 限制保持并提示升级。

### 终端字体与外部终端程序

- 修复直接启动 CMD/PowerShell 时新窗口空白无输出：新控制台独立建立标准输入输出，不再继承桌面进程的日志管道；保留跨 Shell 启动与命令参数。

- 恢复用户自定义字体及其顺序优先，移除强制插入的中文字体；缺失字体或字形交由后续字体回退。只清理可确认的完整历史自动尾部，保存字体选择时不再混入运行时回退栈。
- 设置 → 终端 → Shell/终端类型新增“外部终端程序”：Windows Terminal（兼容默认）、CMD、Windows PowerShell、PowerShell 7。所有外部入口读取最新选择，项目 Shell 与 WSL 发行版/目录继续保留；程序缺失明确报错。
- 直接程序模式按项目分别打开窗口；Windows 仍可使用系统默认终端承载控制台。不改变系统默认终端设置。

### WSL 外部终端启动修复

- 修复 WSL 项目“打开外部终端”误传 PowerShell `-Command` 导致启动失败；WSL 独立使用 Linux Shell 执行 CLI，退出 CLI 后保留交互终端。
- 从 WSL UNC 路径识别发行版和 Linux 项目目录，兼容盘符目录、空格及命令分号；仅调整 WSL 分支，保留 PowerShell、CMD、Git Bash 和自定义终端原有参数。

### 文件浏览器目录展开

- 修复文件浏览器中由 Codex 执行期间创建的目录无法展开的问题。

### Windows 便携包资源补齐

- 修复便携 ZIP 遗漏浏览器端 `apps/web/dist/`（HTML、JS/CSS）及 `cli-manager-daemon.exe`、`cli-manager-web-daemon.exe`，补齐 Web 页面和辅助程序。
- 打包前校验四个可执行文件、Web 入口及资源目录；缺失时直接失败，避免生成不完整的便携包。

### 终端 Markdown 预览回答星标

- 终端 Markdown 预览的历史回答列表支持逐条星标：每行右侧提供行内星标按钮。星标按会话持久化，重开预览、切换分屏或重启应用后仍然保留。
- 列表底部「只看星标」在全部回答与仅星标回答之间切换并显示星标条数，筛选只作用于列表、不改变正文内容。当前回答被筛掉时选择器退化为「已筛选：只看星标」占位文案，而不是回落到第一条星标回答——否则选择器标题与实际渲染的正文会指向不同回答。一条星标都没有时列表显示空态提示。
- 新增 `message_stars` 表（migration 41，`PRIMARY KEY (session_key, message_index)` + 会话键索引），与会话元数据、收藏快照一致只落本地库，不进 WebDAV 同步。星标行额外冗余记录时间戳：`/rewind`、压缩或对话文件重写会让回答下标整体平移，解析时先按下标 + 时间戳双重校验，失配再按时间戳把星标跟随到回答新位置；回答已不存在时星标失效但不误指到别的回答，行本身保留，回答回来后重新生效。
- 星标写入为乐观更新，失败回滚并保留原行；取消星标按解析到的真实行删除（星标可能已跟随到新下标），而不是按当前展示位置删除。读取失败不会把会话标成「已加载且没有星标」，后续刷新仍可重试。
- 星标读 / 写失败不再静默：正文上方显示一条失败提示（`terminal.markdownPreview.starUnavailable`），成功后自动消失。此前失败只写日志，用户看到的是星标「点一下闪一下又消失、完全没有效果」——数据库尚未应用 migration 41 时就是这个表现。
- 修复上述提示在重启应用后仍然出现的根因：部分历史库（由带旧 `providers` 覆盖表的分支演进而来）的 `_sqlx_migrations` 登记里 25–31 整段缺失，而迁移注册表把 25–26 只留作墓碑。迁移器重放 v25 时，`CREATE TABLE IF NOT EXISTS providers` 因同名旧表已存在而变成空操作，紧接着的 `CREATE INDEX ... ON providers(app_type)` 撞上缺 `app_type` 的旧表报 `no such column: app_type`，整条迁移链当场中止；tauri-plugin-sql 又在跑迁移前就摘掉了该 URL 的迁移登记，因此本次进程后续每次 `Database.load` 都直接返回未迁移的连接池——应用照常运行，但此后**任何**新迁移都再也落不了库，migration 41 只是最先被用户看见的那个。现在 `db_repair_known_migration_drift` 在 `Database.load` 前识别「旧 `providers` 表 + 25–26 未登记」并补登记这两条墓碑迁移的 checksum（描述与校验和直接取自迁移注册表），迁移链恢复推进，41 随之正常应用。
- 这里选择补登记、而不是按墓碑 SQL 把原型表补建出来：原型表已随分支移除（`providers/service/migration.rs` 明确要求新代码不得再查询或扩展它们），而主库那张旧 `providers` 表当前已无任何读写方——所有按 `app_type` 查 `providers` 的路径（供应商目录、标题生成）都走独立的 `providers.db`，前端亦不再触达主库该表。因此让 sqlx 跳过重放即可，不必给一张死表补列。
- 顺带消除同源噪声：这条中断此前每次启动都会以 `Failed to load sync store during startup while executing migration 25: no such column: app_type` 的形式出现在日志里。
- 新增 `src/features/app-data/repair/tests.rs` 用测例固定该自愈的边界：旧覆盖表存在时按墓碑 SQL 的校验和补登记且可重复执行，原型表已落库或根本没有 `providers` 表时不介入（把 25–26 留给标准迁移流程）。
- 正文右下角的浮动星标入口按用户反馈移除，标记只保留列表行内一处，右下角恢复为只有「回到底部」与字号控件。行内星标仍为 `tabIndex={-1}`，因此键盘无法直接定位列表项内的星标按钮。
- 与 Radix Select 的交互：行内星标内嵌在 `role="option"` 中，因此吞掉 pointerdown/pointerup/click 及空格/Enter 按键，避免顺带选中该回答并关闭菜单；筛选状态下选择器以 `value=undefined` + placeholder 表达「无匹配项」，不再伪造一个会误导的选中值。
- 新增文案键 `terminal.markdownPreview.starAnswer` / `unstarAnswer` / `starredOnly` / `showAllAnswers` / `starredFilterActive` / `noStarredAnswers` / `starUnavailable`（中英双语），并复用 `Star` 图标，未新增依赖。
- 新增 `scripts/messageStars.test.mjs`，覆盖下标+时间戳双重校验、回退后的时间戳跟随、下标复用与回答缺失时的不误指、重复行去重、按会话缓存与读取失败可重试、乐观写入与失败回滚、按真实行取消星标、失败信号的上报与清除；`scripts/terminalMarkdownPreviewNavigation.test.mjs` 增加行内星标的指针隔离、「只看星标」筛选与占位退化、空态与选择器取值断言、失败提示条的显示与消失。

### Codex 会话用量统计去重

- 修复 Codex 新版 rollout 的用量被重复计入的问题：该格式除累计的 `event_msg/token_count` 外，还会为每个响应写一条 `token_usage_record`，其 `payload.usage` 与同回合 `token_count.last_token_usage` 逐字段相同。扫描现在以累计流高水位差分为唯一用量来源，逐响应记录行整体跳过。
- 此前同一批 token 被计两次：输入与输出翻倍（示例会话真实总 Token 34.1M 显示为 67.7M），且该行的 `cached_input_tokens` 走不到 Codex 归一化路径而落在普通输入上，缓存命中率被稀释到 46%（真实为 91.4%）。
- 修复后示例会话读数为非缓存输入 2.9M + 缓存命中 30.8M + 输出 402K，与 rollout 自身的累计 `input_tokens`/`output_tokens` 精确一致；实时统计、历史会话详情、历史用量汇总与请求日志同步共用该扫描结果，Token 构成、趋势条数、缓存命中率与费用估算一并恢复。未改动前端展示公式与 Claude、Grok 等其他来源的口径。
- 同步提升三处缓存代际，让**已存在且不再写入的旧会话**也能重算出正确数字，无需改动或删除任何会话文件：历史索引磁盘快照 `HISTORY_INDEX_CACHE_VERSION` 13→14（快照复用只比对文件指纹，不提升版本会一直留着翻倍的旧结果）、历史 catalog `parser_version` 6→7、请求日志解析器版本 3→4（旧版本失配后按文件删除重插）。代价是升级后首次打开历史会全量重解析一次。

### 设置页交互与扩展策略警告修复

- 修复设置-MCP与Skill管理页面无法用 ESC 键退出的问题：`hasOverlayAboveSettings()` 现在正确区分设置页自身与真正的上层弹框，只有存在 Modal/Dialog 遮罩时才抑制 ESC 关闭。
- 修复项目未配置扩展策略（Inherit 模式或无记录）时启动终端仍弹出"部分项目扩展策略未能应用"警告的问题：后端现在只在 Custom 模式检测到 invalid IDs 时返回 error 状态，Inherit 与全局 globalOnly 限制静默处理；前端 4 处启动路径（普通创建、远程恢复、分屏、批量恢复）统一移除 globalOnly 警告触发。

### 侧边栏置顶项目定位与分区滚动

- 已置顶项目右键菜单首位新增「定位位置」，紧随一条分隔线把它与其余操作分开。该项仅在菜单来自置顶区时出现：置顶项是主列表节点在 `pin:p:<id>` 键下的副本，菜单据此区分来源，主列表行不重复提供。
- 「定位位置」依次切回「全部」筛选、展开该项目所有折叠的祖先分组（与手动展开同语义，因此会被持久化）、选中该项目，再滚动到它在主列表中的真实位置并高亮。同一项目重复定位仍能重新滚动（请求以单调递增 nonce 驱动，不依赖未变化的选中键）。
- 定位不可达时给出提示而非静默失败，覆盖两种情况：项目已不在树中，以及残留的搜索词把它过滤掉了。首帧未命中会补一帧再判定，避免把同批提交误判为不可达。
- 置顶区与项目列表拆为两个独立滚动区域（VS Code 式），中间以一条分隔线分隔；滚轮按指针所在区域生效，全程不拦截 wheel 事件。置顶区按内容高度弹性收缩，达到可用高度的 30% 后在其内部滚动，列表区拿剩余空间（分隔线自身占位约 9px，故最坏情况下列表区约为 68.9%（实测值），而非独立的 70% 下限）。
- 分隔线在置顶区展开与折叠时保持同一视觉厚度：此前展开态叠加了两层底部内边距（列表包装 `pb` 4px + `.ui-pinned-project-list` 底部 3px），分隔带从 9px 涨到 20px，看起来"变粗"；去掉后两种状态统一为 8px 留白 + 1px 线 + 4px 留白（无头渲染实测一致），且像素级验证线的渲染两种状态本就相同。
- 修正右键菜单的滚动位置保护：此前回写的是外层容器的 `scrollTop`（该值恒为 0，等于未保护），分区后改为回写列表区滚动容器；从置顶项右键时不再误回写置顶区自身的滚动位置。
- 新增文案键 `sidebar.menu.locate`、`sidebar.locate.notFound`、`sidebar.locate.notFoundDescription`（中英双语），并复用同包内已有的 `Crosshair` 图标，未新增依赖。
- 新增 `scripts/pinnedProjectLocate.test.mjs`，覆盖分区结构与容器可滚动条件、原生滚动不拦截 wheel、祖先展开与筛选回退、nonce 重复定位、菜单项位置与批量态隐藏、双语文案齐备。

### 侧边栏项目树视觉减负

- 项目行常态不再铺底：填充只保留给 hover、选中与拖放目标，一屏数十行时不再逐行堆出“每行一块卡片”的质感。
- 分组壳去掉实底与 1px 内描边。该填充色原本就与侧栏底色同值（视觉上等于未绘制），去掉后分组改由组头行的填充与组间距表达，并与暗色分支行为保持一致。
- 选中态收敛为“左侧色条 + 单层主色底”，移除描边与 inset 阴影；同时修复选中行被 hover 时中性 hover 底覆盖选中色的问题（此前两者特异性相同且 hover 规则在后）。
- 圆角收敛为外层大于内层：项目行与分组行由 12px 改为 8px，分组壳由 14px 改为 10px。

## [V1.4.0] - 2026-09-14

### Web 配置页面布局

- 重排本机 Web 服务和 Web 设备连接设置：将运行状态、基础监听、访问方式、登录安全、设备信息及配对操作分组展示。
- 启停/保存操作移动到配置顶部；高级网络选项默认折叠，浏览器访问地址与设备连接地址分别标注，减少首次配置时的认知负担。
- 桌面端配置抽屉使用响应式两列表单，窄窗口自动单列；补齐 `zh-CN` 与 `en-US` 的分组说明和帮助文案，保留现有配置字段与 IPC 调用。
- 修复登录安全区域中密码帮助文案造成两列输入框垂直错位的问题，安全说明统一放在区域标题下。
- 缩短监听地址辅助说明，避免基础监听两列因文案换行导致输入框顶部错位。
- 移除 Web 设备连接区域中无实际用途的软件 ID 展示，保留错误信息提示。

### 版本与发布

- 桌面应用版本统一升级为 `1.4.0`，同步 npm、Rust、Tauri 及锁文件中的应用版本；使用 `V1.4.0` 标签发布 Windows、macOS 和 Linux 安装包及签名更新资源。
- 修复 Windows 发布流程在 Web 资源生成前运行真实 Codex 代理测试、导致 Tauri 构建找不到 `apps/web/dist/index.html` 的问题；测试前先下载校验 SSH Agent 资源并构建 Web 资源，新增资源准备顺序回归检查。

- 文件树、两种搜索和目录空白区域支持 Ctrl/Command+V 与右键粘贴：Windows 资源管理器复制的文件/文件夹导入目标目录，截图保存为带时间与唯一后缀的 PNG；选中文件时粘贴到其父目录。
- 保留原有内部复制/剪切与拖动；Windows 用剪贴板序号识别外部新复制的内容，纯文本或空剪贴板不会误贴旧文件。外部剪切按复制导入，不删除来源；不干扰终端、编辑器或搜索输入框。
- 外部导入先完整暂存再发布，重名确认后仅重试冲突项；保护未保存内容、项目/Worktree 切换、来源与目标重叠、符号链接/联接点和不安全文件名。暂存失败保留原目标，发布失败回滚，回滚异常保留恢复目录并报告路径。
- 导入完成刷新对应目录、搜索与 Git 状态；SSH 维持只读。无需新增依赖，不修改现有 Live Server、终端会话或数据库。

### 文件浏览器多选与批量操作

- 文件树、文件名搜索和代码搜索支持 Ctrl/Command 点击多选文件与文件夹；多选不打开文件或展开目录，选中数量可见，普通点击恢复单选。
- 选中项支持整体拖动到项目内目录、Ctrl+X/C/V 剪切/复制/粘贴以及右键批量操作；保留单项拖到终端的路径行为，多项拖到终端时组合现有路径格式。SSH 项目保持只读，文件快捷键不接管输入框或终端。
- 批量删除统一确认并明确提示永久删除、不经过回收站；父子选择自动去重，同名冲突只在明确确认后重试冲突项，不重复移动已成功项。批次内重名、源目标重叠、移动到自身子目录及未保存编辑内容均受保护，逐项汇总成功、跳过、冲突与失败。
- 批量操作与剪贴板快照绑定项目位置，项目/Worktree 切换后取消剩余操作；批次结束后集中刷新列表、搜索和 Git 状态，保留等待期间产生的编辑内容，避免旧刷新结果覆盖新状态。
- Rust 删除/移动命令拒绝源路径中的符号链接与联接点，避免解析链接后误操作目标；保留已有同路径保护，新增禁止覆盖包含源文件的祖先目录。

### 文件浏览器多选审查修复（#259）

- 修复文件重命名成功后选中项仍保留旧路径的问题，后续 Delete、剪切和复制操作继续作用于重命名后的实际路径；重命名失败时保留原选择。
- 修复 Windows 本地路径大小写变体触发移动目标清理的问题；祖先目录保护按路径组件比较，保留 WSL UNC 与 POSIX 的大小写敏感语义。

### 终端 Markdown 预览加载与滚动导航

- 修复已索引会话的 Markdown 预览排队等待全局历史索引刷新、长时间停留在加载状态的问题；精确会话直接读取，普通搜索、缺失会话和编辑后的刷新语义保持兼容。
- 回答历史列表增加终端风格的可拖动滚动条和固定“跳到列表末尾”按钮；正文新增“回到底部”，标题栏新增“跳到最新回答”，支持重复跳转、键盘操作及中英文文案。
- 滚动和异步读取绑定当前会话及回答，切换会话会废弃旧请求；自动刷新保留正在阅读的回答，正文延迟渲染不丢失显式跳转位置。

### Codex 供应商模型编辑与预览修复

- 修复模型映射中 CLI 模型输入一个字符后失去焦点的问题；映射行保持稳定身份，新增、删除和连续编辑不会重建其他行。
- 修复 Codex 生效配置和字段来源显示旧模型的问题：预览与实际应用共享显式模型覆盖规则，支持 `abc/sdf` 等模型 ID，并保留公共配置继承和未知 TOML 字段。
- 全局配置应用区域移除预览快照、当前指纹和目标指纹展示，保留目标文件、路径、受管字段和变更状态；内部快照校验保持不变。

### MCP/Skills 统一模型与 CLI 适配基础

- 新增版本化 MCP canonical 模型与 SQLite 受管资源表，统一 resourceId、serverKey、传输、环境变量、请求头、secretRef、超时及来源字段，并以 revision 保护并发保存。
- 新增 Claude JSON、Codex/Grok TOML 的解析与字段级投影预览：保留无关配置和未知厂商字段，隔离 perCliExtensions，明确报告传输/超时等不支持项，并在 IPC 返回前递归脱敏。

### MCP/Skills 导入与 Skill 同步

- 新增 cc-switch 只读导入、原生 MCP/Skill 预览与指纹确认应用；来源数据库和源目录不被改写，重复导入保持幂等并支持跳过、替换和另存为冲突策略。
- Skill 完整包发布到应用数据目录，支持本机与 Windows WSL 的 auto/symlink/copy 部署、所有权/哈希检测、外部修改保护、备份恢复及卸载后的可恢复记录。
- 新增 GitHub 仓库/ref/子目录和多 Skill 候选预览，安装锁定解析后的 commit，限制归档大小/路径/特殊文件且不执行仓库脚本；支持取消、失败重试和重复安装跳过。

### MCP/Skills 全局管理界面

- 修复 MCP 离开提示反复出现：确认框不再被空白点击关闭，设置遮罩只响应自身点击；“暂不应用并离开”取消当前 Home 的待应用批次，重新进入不重复提示，新编辑仍正常提醒。
- 修复 MCP 离开提示反复出现：确认框不再被空白点击关闭，设置遮罩只响应自身点击；“暂不应用并离开”取消当前 Home 的待应用批次，重新进入不重复提示，新编辑仍正常提醒。保留编辑器已保存的受管定义，不写入原生配置，也不影响其他 Home 或部分保存已成功的目标。
- Skill 图标和安装详情的卸载操作直接执行，不再二次确认；继续校验所有权、外部修改及并发状态。修复项目 MCP/Skills 点击介绍文字无法勾选的问题，名称与介绍均关联原生复选框。
- 设置 Skills 列表对齐 MCP 行密度：摘要单行截断，共享/异常提示使用名称旁短标记，详情入口改为展开图标；完整说明仍可悬停或展开查看。
- 根据界面反馈将项目 MCP/Skills 卡片收紧为两行轻量列表，取消大面积蓝色选中背景；新增当前筛选结果全选/取消全选，保留隐藏项和已选同名来源，批量操作建立自定义策略。
- 根据界面反馈进一步弱化项目弹框的 MCP/Skills 页签和继承/自定义选中态，改用下划线与中性色层次，避免多个大面积蓝色选中框同时抢占注意力。
- 优化 MCP/Skills 资源行的紧凑布局；MCP 编辑改用 Monaco JSON 编辑器，原生预览在同一只读弹框中自动加载并支持 CLI 切换，展示脱敏合并配置内容。
- Skills 来源、安装记录和高级操作按行展开，保留共享/异常提示；GitHub 安装弹框采用分阶段布局与固定操作栏，明确显示部分部署失败，并修复取消确认先返回时提前解锁原操作的问题。
- 项目/Worktree MCP 与 Skills 策略统一使用紧凑选中行，集中展示身份与状态；支持键盘切换页签，资源列表与有效集合预览独立滚动，底部保存保持可见。
- 移除 Skills 刷新时反复出现的顶部扫描不完整警告，保留按 CLI 的目标检查及展开盘点详情；修复 Claude MCP 未知字段（如 startup_timeout_sec）被跨 CLI 共用保留字段规则错误拒绝，导致项目启动 MCP 快照生成失败。失败提示明确只对未应用部分保留全局状态。
- Skills 同名来源合并为单行，保留不同内容的来源选择与全部安装记录；共享/兼容目录不再点亮其他 CLI 的独立安装图标。状态待检查时点击图标直接带入对应 CLI，MCP/Skill 卡片缩小留白。
- 项目弹框移除环境摘要及 CLI 切换，跟随项目配置并明确提示不支持的工具；保存仅修改当前 CLI，保留其他 CLI 策略。修复未选中同名 Skill 导致启动快照生成失败，以及 Worktree 继承空自定义集合时漏注入的问题；全局继承不再强制生成隔离快照。
- 拖动手柄放入 MCP/Skill 卡片内部名称左侧，移除卡片外侧的独立手柄列；保留键盘排序和已保存顺序。
- 调整 MCP/Skills 可用性：仅显式增删改、导入或开关产生待应用提醒，普通读取、配置差异及读取失败不再触发离开确认；MCP 图标以实际原生配置为初始状态，保存时清理所选服务的原生禁用标记。
- MCP 新增/编辑统一使用常见单服务 `mcpServers` JSON，隐藏内部 ID/来源/CLI 状态并保留其值，编辑区限高、底部操作独立；删除基础表单、CLI 能力卡片和投影预览入口，菜单移至供应商下方。
- MCP/Skills 改为手柄拖动排序，支持键盘操作，顺序独立持久化；Skills 图标合并外部目录盘点，同名外部安装彩色显示但不冒充受管所有权，分 CLI 处理扫描不完整状态。
- 修复中文 Windows 创建链接权限错误未进入 auto 复制回退的问题；Skills 安装失败区分目标冲突、外部修改、链接权限和缺失源包，不覆盖已有外部文件。
- MCP 与 Skills 列表新增名称正序/倒序，按数字自然排序且不修改原始数据；已发现 Skills 同步使用所选排序。
- Skills 主列表精简为名称、两行说明和 CLI 图标，来源、路径及安装管理默认折叠；点击灰色图标自动安装，点击彩色图标确认移除受管安装，外部修改、不可读及多条安装记录禁止快捷移除。
- 新增“保存 MCP 配置”：新增/编辑/删除/导入及 CLI 图标切换后标记待应用，保存时按供应商 Home 逐 CLI 预览、指纹复核并写入原生配置；成功目标独立确认，失败保留待应用并可重试。
- 切换 MCP/Skills、离开扩展设置或关闭设置时提示“应用并继续 / 暂不应用并离开 / 返回”；未应用定义保留，读回核对恢复重启后的待应用提示，保存/编辑期间阻止重复操作与导航。配置预览改为只读，实际写入统一到保存入口。
- 项目 MCP/Skills 策略弹框固定在视口内，资源列表独立滚动，避免弹框默认滚动条遮挡项目资源。
- 移除 MCP 页常驻“应用到 CLI”卡片，改为工具栏“配置预览”按钮打开独立弹窗；保留目标读取和显式确认应用，关闭后清除旧预览，读写期间阻止关闭。
- MCP 导入统一到“导入 MCP”入口，移除原生应用面板中的重复导入按钮；删除扩展搜索框，将 MCP/Skills 页签移入固定顶部区域，与下方滚动内容分离，避免列表穿透页签。
- 修复 MCP 图标开关提示及 Skills 展开/收起缺失翻译键导致设置页崩溃；补齐中英文并新增扩展组件翻译键覆盖及占位符一致性回归检查。
- 修复 Skills 盘点列表在大量条目时被 Flex 压扁、文字和按钮裁切；导入窗口按 CLI 自动提供 Hook 配置及供应商 Home 来源路径，保留手动选择，Skills 也可选择 CLI，窄窗口下导入表单可滚动。
- 补齐全局 MCP 的读取、导入、预览与确认应用：按供应商当前 Home 更新所选 CLI，保留非受管服务和其他配置，使用私有备份、变更指纹与读回校验，并清理已删除受管项。
- MCP 新增基础表单；修改含脱敏字段的资源时保留未改动秘密，支持显式替换或移除。Skills 新增用户、共享及插件目录盘点，显示内置/外部/受管来源、链接与缺失状态，并可直接导入外部技能。
- 页面分别保留成功加载的 MCP 与 Skills 数据，避免某项读取失败清空整个页面；Skills 导入入口默认选择技能目录。
- 修复旧库尚未执行扩展迁移时打开管理页报错：原生仓储在查询前复用现有迁移初始化扩展表，保留数据及迁移校验记录；加载失败显示安全错误码。
- 设置新增“MCP 与 Skills”入口，复用供应商当前环境/Home并支持本机、Windows WSL、MCP/Skills页签、搜索、窄窗布局和中英文文案；扩展页签可按上次设置位置恢复。
- 全局页移除重复的“环境与 Home”编辑卡片，直接读取供应商当前 Home 作为 Skills 部署边界；安装状态查询先按该环境筛选，避免不可用的其他 WSL 记录阻断页面刷新。
- MCP 资源支持 canonical JSON 高级编辑、三个 CLI 独立启用开关、能力矩阵和脱敏 JSON/TOML 投影预览；开关更新只修改完整受管记录中的目标字段，不覆盖已存秘密。
- Skills 页面展示受管源包与当前环境/Home的实际安装状态、请求/实际同步方式、外部修改/缺失状态，并支持按明确 CLI 和 auto/symlink/copy 方式部署、卸载和恢复备份。
- 导入与 GitHub 向导提供来源扫描、候选选择、冲突策略、固定 commit、目标 CLI/同步方式、取消和逐项结果；部分失败会保留源包并显示失败目标。MCP 原生配置通过独立的预览确认操作应用，不在导入或保存资源时自动覆盖配置。

### MCP/Skills 项目与 Worktree 策略

- 修复 Codex 项目级 MCP 仅写入 `enabled` 导致 `config.toml: invalid transport`：项目覆盖现在包含 stdio 的 `command`/`args` 或 Streamable HTTP 的 `url`，并显式保留启用状态；本机直接启动时将项目供应商、MCP 与 Skill 覆盖写入一个受管 profile，命令只携带 `--profile`，WSL、非直接命令或文件写入不可用时回退到同一批 `-c` 参数。Claude 继续将供应商设置与 Skill 合并到同一 `--settings` 快照，MCP 按 CLI 规范保留独立 `--mcp-config`。
- 修复 Codex 项目级 Skill 未生效：选中的受管包先临时物化到项目 `.agents/skills`，再用合并 profile 关闭 Codex 内置 Skill、按实际发现路径关闭全局/项目其他 Skill 并重新启用所选项；快照释放时按哈希和引用安全清理临时目录。项目策略列表按精确名称合并来源，勾选仍保留包 ID，选中同名多个来源时由后端明确报告冲突。
- 项目和 Worktree 新增独立的 MCP/Skills 策略编辑入口；每个 CLI 分别支持继承或自定义集合，预览实际全局状态、有效集合、启动时应用集合和失效选项，取消不会写入策略。
- 新启动和创建新进程的恢复按项目/Worktree、CLI、环境和策略 revision 生成受管快照：Claude 使用 `--mcp-config`/`--strict-mcp-config` 与保留原设置的 `skillOverrides`，Codex 本机直接启动使用合并项目 profile，WSL 或不支持 profile 的命令使用 `-c` 与路径级 `skills.config`；不改写原生项目/全局配置。
- 现有进程、daemon 重连保留原启动快照；关闭、恢复失败和启动时垃圾回收只释放 CLI-Manager 自有快照。SSH 与无法识别 WSL 身份不触发本机写入，Grok 项目级策略在受管 Home 等价性验证完成前明确仅支持全局。

### 大型仓库 Git 变更面板性能（#257）

- 修复数万文件变更时打开 Git 面板卡顿的问题：变更树按视口虚拟渲染，大列表在 Worker 中建树，失败时分批构造；完整保留文件列表、目录批量操作、分组、右键及拖拽能力。
- 合并同仓库的在途刷新请求，写操作后的刷新等待最新快照；相同数据复用树和选择状态，项目/仓库切换及面板关闭后丢弃旧结果，减少重复扫描与渲染。

### Pi CLI 全屏 TUI 修复

- 修复 Windows/WSL 中 Pi CLI 全屏 TUI 的 MCP 直连工具提示覆盖底部输入框问题；跨 PTY 帧过滤该提示并保留其他终端输出。

### 项目栏已置顶快捷入口

- 项目侧边栏新增默认展开的“已置顶”文件夹式分组，仅在存在置顶项目时显示；支持从项目行或右键菜单置顶/取消置顶，置顶关系按项目稳定 ID 持久化并参与偏好同步。
- 新增“已置顶”项目筛选项；置顶项目沿用现有启动、终端操作、Worktree、WSL/SSH、外部终端和批量选择行为，置顶区域不参与树拖拽排序。
- 置顶分组支持收起状态记忆、展开/收起侧边栏和键盘操作；项目筛选入口继续遵循设置开关且默认隐藏，置顶按钮位于启动按钮左侧，中英文文案与无障碍标签同步覆盖。

### Worktree 强制合并与改动恢复

- 主工作区存在未提交改动时，普通 Worktree 合并仍保持安全阻断；用户可在完成对话框中主动选择强制保存并合并，二次确认弹框不会因点击外部或按 Escape 关闭。
- 强制流程使用包含未跟踪文件的 stash 保存主工作区改动，合并后按本次 stash OID 自动恢复并保留 stash；保存、合并、中止或恢复异常时保留 Worktree，不进入清理步骤。
- 新增 stash 恢复冲突、底层失败和冲突文件指引，中英文文案与无障碍标签同步覆盖。

### Git 提交历史布局与滚动条

- 修复窄面板下 Git 提交历史外层固定最小宽度导致的整体横向滚动，三栏工作区改为自适应布局。
- 提交历史内部滚动区域统一使用终端面板的滚动条主题样式。

### Git 工作区入口与分栏拖拽

- Git 功能统一使用终端操作栏入口，移除项目侧栏底部重复的 Git 按钮；变更使用终端侧栏，历史使用底部工作区。
- Git 工作区的引用栏、提交列表、提交详情支持拖动分隔线自定义宽度，顶部边界也保留可拖动的高度调节命中区。

### Git 工作区日志与变更双布局

- “日志”页保持现有自适应三栏提交历史展示与可拖动分隔线；点击“变更”后退出底部 Git 工作区，恢复为 V1.3.9 及之前的终端侧边栏布局。
- 变更侧栏继续复用原有文件树、暂存、提交、分支切换、拉取/推送与冲突处理能力，避免在底部工作区内嵌窄面板。
- 修复变更侧栏“历史”Tab 仍打开侧栏内旧列表的问题：现在切换到独立的底部三栏历史组件；底部“变更”Tab 切回侧栏，两种组件互斥显示，Git 入口高亮跟随任一视图。

### Codex Goal Hook 状态与通知

- 修复旧 Hook 进程未携带 goal 字段时，已完成 Goal 仍保持运行态且没有通知的问题：本机接收边界按精确会话只读补全状态；已有字段、WSL/SSH 及其他 CLI 不触发本机补查，查无记录仍保持未知。

- 修复 Codex `/goal` 的阶段性 `Stop` Hook 被误判为整段任务完成的问题；Hook 现在只读查询 `thread_goals`，兼容当前 `goals_1.sqlite` 与旧版 `state_5.sqlite`，查询失败时安全保持非完成态。
- goal 处于 active 时 Tab 保持运行中且不发送完成通知；complete 才显示绿色完成并对重复事件去重，paused/blocked 显示关注态，预算/用量限制显示失败态。
- 状态契约贯通本地、WSL 快照、daemon、第三方通知、SSH spool、远端接管和回放；普通 Codex turn 与其他 CLI 的既有 Hook 行为保持兼容。

### Git 工作区工具栏质感

- 优化 Git 工作区仓库下拉框与 Fetch、拉取、推送按钮：统一控件高度、圆角和间距，使用低饱和纯色表面、细描边、轻微内高光及交互反馈；仓库选择改用 200px 紧凑宽度的应用内菜单，触发器与展开层统一使用终端面板配色，并保留键盘导航与焦点管理。

### Git 面板滚动条

- 恢复 Git 日志表、分支树与提交详情使用的细滚动条样式：滑块宽度为 6px，默认半透明并在悬浮时加深，避免暗色面板中出现突兀的亮白粗滚动条。

### 实时统计工具明细

- “工具与扩展”卡片不再只展示每类前 4 项；实时统计中可在固定高度的明细区域滚动查看全部内置工具、MCP 与 Skill 调用，生成完整长图时仍会展开全部明细。

### 浅色主题 Git 入口样式

- 修复项目侧边栏 Git 按钮选中后显示为黑色渐变块的问题；浅色主题下保持按钮背景不变，仅使用更深的主题色边框与图标表达选中状态。

### 新安装默认主题组合

- 新安装及缺少对应设置键的用户默认使用浅色 `Apple Mono` 应用配色、`Windows Terminal Campbell` 终端主题与“经典终端”侧边面板皮肤；已有用户的持久化选择保持不变。

### 工作区布局入口精简

- 移除应用标题栏中的项目侧栏、终端辅助面板与 Workspan Tab 栏三个快捷按钮，布局调整统一收纳到“…”菜单。
- 布局菜单选中项取消块状背景，改用主色文字、图标和勾选标记表达当前状态，使菜单视觉与整体界面保持一致。

### 后端注释扫描问题修复与加固

- 修复 Provider JSON/TOML 数组脱敏与密钥保留遍历、故障转移队列恢复、全局多 Home 切换 journal/回滚/备份校验，以及 SQLite WAL busy 和备份文件碰撞问题。
- 为 WSL stdin、daemon 写入、Hook stdin、外部命令、Codex profile/恢复请求、HTTP 响应、SSE、脚本探测和 Capability 文件补齐总期限、容量上限或字节安全解析；错误与 crash context 在返回或记录前脱敏。
- 收紧终端背景图常规文件、扩展名、canonical 根和 symlink 清理边界；同步 ZIP 不再覆盖已有目标，文件同路径 copy/move 在删除前拒绝，Git tag 与 Unix 文件定位/启动目录语义保持跨平台一致。
- OpenCode Hook 仅在投递成功后提交去重状态并使用 5 秒请求期限；子代理订阅替换可靠停止旧线程，Codex proxy pending resume 限制为 64 项，相关容量测试改用真实状态夹具。
- 建立逐项安全加固 PRD 与处置台账；需要公开协议、跨存储事务或真实 Unix/WSL/SSH 环境的观察项保留为明确后续任务。桌宠 ID/卸载路径问题按本次范围要求未修改。

### 后端方法注释（持续完善）

- 已为SSH Agent 发布供应链/启动计划/传输/代理/AskPass 与辅助入口、构建脚本、桌面/SSH Agent 入口、Agent 文件操作/附件上传/历史索引/检索/恢复预检/bridge 协议/安装/回滚/卸载/版本/布局/能力诊断/Git 主模块/Diff/提交历史/工作区工具/Hook 配置主模块、JSON 辅助与配置事务测试/Hook 运行时与事件落盘、历史解析/索引/编辑/备份/智能标题/用量统计、状态栏/配置档案、桌宠/能力诊断/数据库修复、本地/WSL/SSH Git 与文件操作/Live Server/Worktree、桌面远程 SSH/cc-connect/接管/更新与回归测试、共享能力诊断/迁移注册与回归夹具、共享文本编码、Hook/Kimi 配置、远程历史解析、进程/Shell/WSL、daemon 客户端/服务端/HTTP 路由/SSH 桥接/PTY 管理、桌面 Hook 配置/监听/仲裁、项目分组路径继承/事务删除、系统通知/任务栏提醒/声音校验、Codex 接管代理/协议转发/恢复校验、子代理转录读取/路径解析/发现/订阅、Shell 扫描/原生图标/外部终端/系统路径打开/终端背景图片/PTY 命令入口/启动准备/边界/颜色/平台实现、daemon 服务端测试/路由监听/启动/进程治理/熔断/发现/协议/传输/回放/事件、同步/备份服务、IPC 与数据库恢复、通知适配器/分发/发送入口/HTTP/事件模型、CC Switch 数据库桥接、供应商全局应用/预览缓存/热切换/日志恢复/导入/旧引用迁移/问题处理/路由服务/代理设置/作用域/启动快照/旧历史恢复/路由命令/服务协调/接管编排/导入测试/Home 选择/缓存/全局配置回归测试/配置生成/本机/WSL 配置文件访问/IPC 入口/仓储辅助/目录管理/引用检查/配置文档处理/仓储回归测试/密钥管理/故障转移队列/公共配置/运行时配置/历史迁移测试/数据库初始化/迁移/备份/Grok 配置投影/环境诊断/模型查询、共享网络客户端、辅助文本请求、命令建议/路径补全、WebDAV 客户端、文件监听、图形策略、数据目录/迁移、系统凭据、日志/崩溃收集、运行诊断及系统功能模块的 5930 个函数/方法补充中文说明，明确数据处理、配置所有权、失败边界及持久化/进程副作用；仅增加普通注释并压缩少量空白行，不修改运行逻辑。
- 后端资源、构建/发布/安装入口及跨进程契约测试脚本同步补充函数说明；45 个 JS/TS 文件的 425 个 callable 通过去注释 AST 等价校验，15 个 Shell 函数通过语法与基线等价检查，16 个内嵌脚本 callable 由宿主侧注释记录且生成文本保持不变。新增后端注释规范，明确范围、准确性、属性邻接及多语言等价验证要求。

### 实时统计一键截图

- 实时统计标题栏新增与刷新按钮同风格的截图图标，一键将当前启用卡片的完整滚动区域生成长图并复制到系统图片剪贴板。
- 长图保留当前主题、中英文、卡片顺序、Canvas/SVG 图表；截取时不改变面板滚动位置，不包含截图/刷新按钮及弹出对话框。
- 增加生成中、成功及失败提示，阻止重复点击；超长图片等比缩放并限制像素预算，异常时释放离屏副本和原生图片资源。
- 截图在普通缩放屏幕下也至少按 2 倍像素密度生成，并可跟随高分屏提升至 3 倍；极端长图继续在安全预算内等比缩放，避免文字和图表放大后模糊。

### 多 Agent 工具记录、MCP 健康与 WSL 恢复

- 统一原生历史工具事件的 MCP 分类、调用去重和结果状态，修复 MCP 在历史索引读回后被当作内置工具的问题；已有派生索引按解析器版本重新生成。
- 补全 Codex custom_tool_call_output 和编排脚本内的静态调用点；推断调用单独标记、单独计数，不计入实际调用总数或 MCP 健康证据。
- 精简推断工具统计展示：移除额外嵌套调用点计数提示，并从“嵌套工具”和“MCP”分组标题中移除“推断”后缀。
- 五类 Agent 能力诊断仅使用当前绑定会话的明确结果，探测未提供健康信息时保留已有证据，并解释“健康未知”。
- 六类已有恢复命令统一支持 WSL 发行版、Linux/UNC 路径、带空格目录与 worktree 匹配；Linux cwd 通过 wsl.exe --cd 传递，启动前验证目录，避免 Win32 267。未支持恢复的来源禁用入口。

### PR #252 合并兼容与安全修复

- 合并 Git 提交历史、工作区与增强工具实现，保留当前终端布局、工作区背景、SFTP 下载/删除和 SSH Agent 既有能力；Agent `0.1.14` 统一使用 protocol `1.15`，并分别协商 `gitHistory` 与 `gitWorkspaceTools`。
- 用量数据库启动检查会验证必需表、索引、最终视图列与 migration marker；缺失索引可幂等补齐，过期 marker 会更新为当前 SQL checksum，避免健康误判或后续 migration 冲突。
- Git 提交整理的恢复引用改用纳秒时间戳与原始提交前缀，降低覆盖旧恢复点的风险；补齐 SSH capability 回归、Node 20 测试兼容及 Git 引用树/增强工具弹窗的键盘和对话框语义。

### 桌面宠物安全修复

- 桌宠包、目录查询与卸载共用的 ID 校验现在要求 ID 是单个普通路径组件，拒绝 `.`、`..` 及其首尾空白形式，避免递归卸载逃逸受管理安装目录；合法含点 ID 与现有错误码保持兼容。

### Web 关闭同步桌面终端

- 修复网页端关闭后桌面端标签仍残留的问题；Web close 现在复用桌面端 `closeSession`，同步清理 PTY、标签、Workspan 和持久化状态。
- 修复网页关闭按钮将 React `MouseEvent` 误当作设备 ID、导致 close 命令被服务端丢弃的问题；关闭回调现在显式无参数调用，并对已失效的桌面会话按幂等关闭处理。
- 关闭命令增加待发送记录，浏览器连接未就绪或设备重连时自动补发，并在桌面端报告会话已退出后清理记录，避免网络抖动导致网页已关闭而桌面标签残留。
- Web 工作台支持同时保留多个真实终端标签；启动第二个项目时不再断开第一个终端，可通过项目名标签切换并单独关闭，标签切换同步对应项目上下文。
- 当前终端标签使用动画帧高频刷新，后台标签改用低频定时器和有界批次；各标签独立保存输出缓冲和渲染游标，切回时不会集中重放造成卡顿或闪屏。

### Web 终端关闭与桌面首帧重绘

- Web 工作台终端右上角新增关闭按钮，复用现有 detach 链路关闭当前网页终端视图，不结束桌面端 PTY。
- 桌面终端首次布局完成后增加二帧 fit/viewport 刷新，降低窗口启动恢复或 PTY 重连时出现灰色未绘制区域和乱码的概率。

### 桌面 Web 后台失效时全局卡顿

- Web 设备同步网络/凭据/启停命令从界面线程移到阻塞任务池，保持 IPC 名称、参数及操作输出顺序不变。
- 本地后台连接使用明确 IPv4 回环地址、200ms 连接期限和按发现身份隔离的 3 秒失败冷却；不自动重放可能已执行的请求。
- 未连接或未配对时暂停终端/操作高频轮询，只保留不重叠的 3 秒状态检查；恢复后自动续接轮询与工作区发布。
- 识别重启后后台 PID 被无关程序复用的失效发现记录；不结束无关进程、不清空项目、会话或配对配置。

### Web 终端输出性能（待现场验收）

- 实时终端输出改为独立订阅流，避免每批字节触发整个工作台 React 状态更新；同尺寸小帧按动画帧合并写入 xterm。
- 完整回放收齐后提交 reset 与数据；attach 新增可选 afterSequence 字段，支持浏览器提供渲染游标，并跳过同一启动结果的重复 attach。
- 已通过类型、构建、协议及隔离 Chrome 回放/突发输出测试；持续输出、断线分片恢复和现场闪烁仍需验收，本条不代表桌面启动卡顿已经修复。

### Web 停服端口残留与终端黑屏

- 修复安装版 Windows socket 被辅助进程继承、服务线程退出后 9090 仍占用并导致 10048/10060 的根因：桌面依赖锁定中的 mio 从 1.1.1 更新至 1.2.2。新增基于桌面依赖的句柄检查与十轮辅助进程存活期间停服/重启回归。
- 串行化服务启动、停止、重启与运行中配置变更；停止超时保留线程管理权并显示“正在停止”，不再允许启动第二份。设置页后台状态刷新不覆盖未保存的表单。
- 单个大终端回放帧拆为有界批次，保留 ANSI/UTF-8 字节、尺寸、重置和 ACK 顺序；取消旧挂接排队输出，修复 xterm 卸载后的异步写入。
- 终端输出拒收提供不含正文的具体诊断并显示终端错误，不再断开整个设备；离线状态优先于旧“运行中”。本地 Web daemon 协议升至 6，支持旧 1–5 版受限升级。

### Web 断线恢复

- 合并浏览器历史刷新请求，跳过回放中已由当前快照覆盖的历史失效通知；首次连接不再按每条历史通知发起两次 HTTP 请求。
- 浏览器连接与项目/会话选择解耦，清理旧连接回调；握手与心跳超时自动重连，HTTP 请求有超时和取消机制。
- 内嵌 Web 服务停止时显式取消独立的 WebSocket 升级任务，支持带活跃连接停止后在同一端口重启。
- 设备 daemon 与兼容内置设备连接均支持连接取消、读写期限和代次校验，停止后的旧线程不能覆盖新连接状态；本地 daemon 协议升至 5，修正旧 1–4 版的受限升级握手。

### Web 真实对话与手机授权

- 修复 Web attach 已在桌面显示的 PTY 时把 replay/reset 再次广播给桌面 xterm、导致 TUI 空白和灰块的问题；Web 终端改用独立 PTY observer 连接，replay 与 ACK 按连接隔离，Web 断开不会关闭真实 PTY。
- 终端尺寸改为单一控制端：桌面 xterm 已挂载时由桌面控制，Web 按输出帧中的真实行列数镜像；桌面未挂载时 Web 自动取得 resize 权限，避免两个不同 viewport 反复改写同一个 ConPTY 尺寸。
- 内嵌 Web 服务允许监听指定的本机局域网或虚拟网卡 IP，也可显式使用 `0.0.0.0` / `::`；具体地址必须属于本机网卡，所有网卡监听必须配置精确 Origin，设置页显示网络暴露风险。
- 运行中的 Web 服务保存新监听地址、端口或 Origin 后会立即重启；新监听启动失败时自动恢复原配置和原监听，HTTPS Origin 自动启用 Secure Cookie，HTTP 虚拟组网地址保持可用但依赖组网本身的传输安全。
- Web 终端批次保留每个 PTY 帧的 reset/replay、行列数和顺序，并限制单批大小；设备协议升至 3、本地 Web daemon 协议升至 4，升级时会回收不兼容的旧 daemon。
- Web 工作台主区域改为 xterm 真实终端，不再用聊天卡片拼装 CLI 回复；浏览器通过已认证的设备 WebSocket attach 到桌面同一个 PTY，原样接收 ANSI 输出并转发键盘输入与尺寸变化，终端实时帧不写入 Web SQLite。
- 项目侧栏成为终端启动的唯一项目/Worktree 上下文；启动结果返回真实 PTY ID 后自动挂接，切换项目、设备、返回主机或退出登录时主动 detach，避免沿用旧项目终端。
- PTY 输出按 16ms 合并后转发，重放快照带终端重置序列；终端命令队列有界，输入长度、尺寸、设备归属和移动端设备 scope 均在服务端校验。
- 内嵌 Web 服务先占用监听端口，再打开数据库和更新设备状态；桌面端仅在监听及初始化完成后报告 running，端口冲突会同步返回明确失败，不再出现“显示已运行但页面无法访问”。
- 修复 Web 会话在 CLI 尚未完成 initialize 就退出时，把临时 operation ID 当成真实 Session 持久化，导致后续提示反复报 `history_context_not_found` 的问题；只有收到 `session_started` 的会话才可列出和恢复，升级前遗留的失败假会话会自动隐藏，浏览器缓存中的无效 Session 也会在历史刷新时清理。
- Web 恢复会话改为按 Session ID、来源和项目目录精确查询桌面历史，未命中时会先强制刷新历史索引再校验，不再依赖界面当前加载的前 20 条记录；项目侧栏继续作为唯一项目上下文，旧会话不会把消息发送到其他项目。
- 修复项目 `cli_args` 保存为 `codex resume <session>` 时，Web 结构化运行时把终端恢复子命令错误放到 `app-server` 前、导致 `cli_exited:initialize` 的问题；Web 会话现在只使用已校验的 `sessionId` 执行 `thread/start` / `thread/resume`，并以有界、非敏感错误码保留 CLI 退出诊断。
- 修复内嵌 Web 服务重启时仅等待两秒却不回收旧线程，长连接可继续持有旧 SQLite pool 并与新服务争锁的问题；停止/重启会等待托管线程退出，服务端有界关闭活跃连接，会话事件在写前使用 `BEGIN IMMEDIATE` 避免延迟事务升级产生 `SQLITE_BUSY_SNAPSHOT`。
- 修复 Web 对话在桌面进程未设置 `CODEX_HOME` 时无法读取项目级 Provider profile 的问题，读取路径与 Provider Home 管理保持一致。
- 项目侧栏改为对话上下文的唯一选择入口，移除顶部重复项目下拉；侧栏项目/Worktree 快捷启动会同步当前上下文，避免后续消息发送到先前项目。
- 显式声明主程序与三个后台二进制，确保安装包包含 Web daemon，而非仅编译但遗漏封装。
- Web 对话改由 Rust 管理结构化 CLI 进程，支持 Codex app-server 和 Claude JSON 输出，不再依赖 `SessionStart` Hook 才发送首条消息；保留 Provider 配置、会话归属检查与审批边界。
- 助手正文、流式增量、轮次状态贯通设备与浏览器，消息持久化和回放同事务；设备 ACK 后才移除待发送帧，刷新/断线恢复不会重复执行请求或重复渲染消息。
- 新增会话详情和用户按需选择的桌面历史正文同步；不自动上传全部本地历史。
- 新增手机二维码、单次短期授权票据、指定电脑范围的浏览器 Cookie、授权列表和撤销；二维码要求可达 HTTPS 地址，内嵌服务仍默认仅本机访问。
- 手机界面补齐后台恢复、软键盘安全区、消息发送防重和双语反馈；旧 Web daemon 协议升级会检查未完成操作，避免同版本安装包继续使用不兼容旧进程。

### Web 管理 P0 基线

- 在当前主干恢复 Web 管理基础链路：Axum 服务、浏览器登录、Cookie 会话、设备配对、设备在线/离线状态、心跳与断线重连。
- 桌面端接入 Web Device Bridge 与独立 web daemon，发布分组、项目和 Worktree 工作区树；浏览器工作台支持 `conversation.start`、`conversation.prompt` 与已有会话恢复。
- 操作状态统一为 submitted、waiting_device、accepted、running、succeeded、failed、rejected、timed_out、canceled，并保留服务端幂等键和桌面端原生确认。
- 配对/重连后立即刷新工作区；完成回执采用有界重试，设备离线或队列异常不会无限占用桥接线程。P0 暂不包含文件传输、独立 Git/历史/分析页、SSH 对话和 Web Provider 管理。
- Web 工作区与历史会话改为使用项目/Worktree 不透明 ID；本机绝对路径只在桌面端解析，服务端对旧快照路径做脱敏并新增历史上下文索引。

### Web 管理 P1

- 管理工作台补齐项目/Worktree 上下文下的文件浏览、文件搜索、文本/图片预览和统一 Diff 查看；结果按大小限制传输，避免大文件阻塞设备 WebSocket。
- Git 管理新增按相对路径查看文件 Diff，并提供空白处理和上下文行数选项；现有状态、分支、暂存、提交及网络操作继续沿用确认和幂等边界。
- Web 服务监听地址和端口支持命令行 `--bind` / `--port`、`CLI_MANAGER_WEB_BIND` / `CLI_MANAGER_WEB_PORT` 与 `data/web-server.toml`，开发脚本参数和 Vite 代理会同步使用实际端口；非回环监听仍强制 Secure Cookie。
- 桌面设置新增本机 Web 服务管理：默认手动模式，可在设置页保存监听地址、端口和管理员凭据，按需启动、停止或重启；可选开启随应用自动启动，服务退出时由桌面端回收。

### 文件浏览器 Markdown 链接导航

- 修复文件 Markdown 预览中的无语言 fenced block（例如 ASCII 流程图）被按行内代码染成终端强调蓝的问题；顶层代码恢复块级等宽布局，保留空格与换行并使用正文前景色，长内容可横向滚动。

### Tauri 开发构建与缓存优化

- Windows
pm run tauri dev` 预构建主程序与 Codex proxy 时统一 Cargo 的 feature、target、profile、target-dir 和 `TAURI_CONFIG` fingerprint 输入，减少共享 Rust library 的重复构建；源码未变化时继续由 Cargo fingerprint 复用已有产物。
- 开发 profile 保留主程序基本源码定位并关闭依赖的完整调试符号，降低 `.pdb`、对象文件和增量缓存占用；新增
pm run tauri:clean:dev` 与
pm run tauri:clean`，用于手动清理当前仓库的开发或全部 Cargo 产物。

### SSH Host 远程附件传输

- 启动前补齐旧数据库缺失的 `ssh_hosts.attachment_root` 列并同步修复 migration 登记漂移，避免编辑 SSH Host 时出现
o such column: attachment_root`；编辑器错误提示固定在滚动区域外，始终可见。

### 其他修复

- 修复 Release 安装包中 Web 管理页面静态资源目录被展平导致的白屏问题。
- 修复 Web 设备连接设置在状态刷新时覆盖用户正在编辑的服务地址。

### 其他修复

- Web 端终端关闭语义修复：关闭按钮现在会结束桌面端对应 PTY 会话并同步状态；页面切换、刷新和断线仍使用 detach。

### 其他修复

- Fix desktop terminal first-frame PTY subscription timing; add Web terminal scroll-to-bottom control and custom device removal confirmation.

## [V1.3.9] - 2026-09-07

### WSL AI CLI 图片粘贴与格式扩展

- 内置终端新增 `Alt+V` 图片粘贴桥接：从 Windows 剪贴板读取位图或复制的图片文件，转换为受控附件目录中的 PNG 后再交给 CLI，Codex/Claude 不再依赖 WSL 内的 `wl-paste`、`xclip` 或 PATH 中的 PowerShell。
- 增加 PNG/APNG、JPEG/JPG/JFIF、GIF、WebP、BMP/DIB、TIFF 和 ICO 的识别与转换；HEIC/HEIF 明确拒绝，无法安全解码的 SVG/AVIF 失败关闭，并保留大小、像素、符号链接和附件数量限制。
- 为 Claude/Codex、Gemini/Qwen/OpenCode/Kimi/Crush/Pi 及 Aider 增加图片输入能力分级；WSL shell 路径会自动转换为 `/mnt/<drive>/...`，恢复会话时 Claude 也会识别固化的会话工具。

### 修复桌面宠物状态气泡裁剪

- 桌宠窗口不再依赖固定的 `190 × 210` 尺寸；窗口显示状态气泡和宠物舞台的实际渲染边界，并在内容超出时按 DPI 动态扩展或恢复窗口。
- 扩展窗口保持宠物底部中心锚点和用户位置不变，屏幕工作区边缘会限制最终坐标；菜单展开期间暂停自动调整，避免与菜单窗口几何计算互相覆盖。
- 增加渲染边界计算测试，覆盖顶部裁剪、水平超出、缩回、DPI 缩放和工作区边界。

### JetBrains 风格 Git 工作区

- 项目侧栏底部新增 Git 工作区入口，在主内容区以引用树、彩色提交拓扑表格和提交详情三栏展示仓库历史；关闭后原终端、分屏、Workspan 与 PTY 继续保留。
- Git 工作区改为从主内容区底部展开的可调整高度工具窗口，提交详情中的变更文件按完整目录树展示并支持展开、收起和 Diff 查看。
- 工作区支持多仓库切换、提交/作者/SHA 搜索、50 条游标连续加载、本地与远程分支分组、已加载标签、可调整引用栏和详情栏宽度，以及中英文 24 小时时间显示。
- 提交详情与文件列表按需加载，点击文件继续复用现有只读 Diff Viewer；搜索结果不会跨被省略的提交绘制伪连线，项目、仓库、Transport 或搜索变化时会丢弃迟到请求。
- “变更”页复用现有 Git 变更面板与 Local/WSL/SSH Transport Lease；SSH 根仓库空 ID、旧 Agent capability 提示及现有暂存、提交和网络操作边界保持兼容。

### Git 工作区增强工具

- 分支引用树支持最近分支、收藏分支和搜索；分支、远程分支与标签提供检出、比较、复制、创建分支、推送/删除标签及上下文相关操作。
- 历史支持当前分支、全部引用或指定引用，并可按作者、日期和路径过滤；提交菜单增加复制 SHA/提交信息、查看父提交、导出 Patch、Cherry-pick、Revert、Reset 和创建标签。
- 新增 Stash、Remote、Reflog、文件历史/Blame、Bisect、Submodule 和受控提交整理工具；危险操作二次确认，强制推送固定使用 `--force-with-lease`，提交整理前创建恢复引用。
- 本地、WSL 和 SSH 共用 `GitTransport` 契约；SSH Agent 增加 `gitWorkspaceTools` capability（`0.1.14` / protocol `1.15`），旧 Agent 在发送请求前提示升级。

### 修复大型数据库间歇性写锁

- 修复用量数据库每次建立连接都会重复执行历史请求日志全量回填、重建视图和写入迁移标记的问题；健康 Schema 现在只执行只读一致性检查，旧库缺表、缺列或缺少迁移登记时仍保留兼容自愈。
- 修复活跃会话请求日志更新时按 `data_source + file_path` 扫描整张 `usage_records`，导致百万级数据库长时间占用 SQLite 写锁的问题；清理现在复用 `request_logs` 的文件索引解析请求 ID，再通过 `usage_records` 主键定向删除。
- 项目增删改、Hook、Replay、SSH 和 Provider 等共享主数据库的写入不再被每分钟请求日志同步阻塞；现有请求日志去重、统计口径、同步周期、数据库 migration SQL 与 checksum 保持不变。

### Git 提交历史

- Git 面板新增“变更 / 历史”切换；提交历史按每页 50 条展示标题、短 SHA、作者、24 小时时间与引用标签，支持按提交信息、作者和 SHA 搜索。
- 提交详情按需加载变更文件、增删行与二进制状态，点击文件复用现有只读 Diff 查看器；Merge 提交首版固定与第一父提交比较，不提供暂存、回滚等写操作。
- 本地、WSL 与 SSH 项目使用统一 Transport 契约；SSH Agent 升级至 `0.1.14` / protocol `1.15` 并声明 `gitHistory` 与 `gitWorkspaceTools` 能力，旧 Agent 会在请求发送前提示更新。
- 历史请求按项目、仓库、分支和 transport 隔离，切换上下文时丢弃迟到结果；空仓库、Detached HEAD、浅克隆、Worktree、重命名和二进制文件保持只读兼容。
- 修复历史视图首次打开时自动展开最新提交且无法再次点击收起的问题；提交现在默认收起并支持点击切换。提交 Diff 加载器保持稳定，不再因 Git 状态刷新或父组件重渲染而反复清空、重新加载。

### cc-connect 多平台配置校验

- 修复全新远程连接配置默认启用空白 Telegram，导致飞书、企业微信等平台配置正确仍被隐藏的 Telegram allowlist 阻断保存的问题；新 Profile 不再预启用任何空白平台，历史单平台和已保存多平台配置保持兼容。
- 设置页新增全部已启用平台摘要，可直接切换到对应平台编辑；保存时 Telegram、飞书、微信、企业微信的 allowlist 错误会明确显示所属平台以及必填、通配符或格式错误原因。
- Rust 保存边界继续对全部已启用平台严格校验，未启用平台草稿不参与校验；微信扫码授权隔离和 cc-connect 配置格式不变。
- 修复从历史会话保存到侧边栏的项目因 `cli_args` 携带旧 `resume` / `--session` 参数而无法远程托管的问题；启动 cc-connect Agent 前会移除旧会话选择参数，实际托管仍以当前会话的 `cliSessionId` 为唯一恢复目标，其他启动参数保持不变。该处理覆盖 Codex、Claude Code、Pi 与 OpenCode，并对飞书、Telegram、微信和企业微信统一生效。
- 修复本地 Codex 托管 app-server 只继承 Provider 地址、密钥和模型参数子集，导致同一 `cliSessionId` 与本地 TUI 的快速服务、压缩等运行配置漂移并可能长期无回复的问题；代理现在结构化加载 Native Provider 生成的完整 profile，将其展开为 app-server 支持的 `-c` 覆盖后再锁定登记 Provider/模型。普通 Codex 命令仍使用原 profile，超出 Windows 安全命令行预算时明确失败且不截断。
- cc-connect 日志开启时新增 Codex app-server initialize、thread/resume、turn/start、完成、错误与审批阶段诊断；日志关闭时不输出该诊断，且任何模式均不记录用户消息、响应正文、文件内容或 Provider 密钥。Telegram、飞书、微信和企业微信共享同一链路，SSH 与其他 Agent 托管不受影响。
- 修复 Codex 子 Agent 已经继续执行或完成工具调用后，延迟 15 秒再次弹出待审批提醒的问题：Codex Hook 现在通过静默的 `ToolStart` / `ToolStop` 生命周期事件在共享后端入口消解旧审批，支持事件乱序、缺少 tool ID 时的精确工具名关联和多子 Agent 隔离；内部进度不会进入终端、桌面宠物、toast、任务栏、系统/第三方或远程托管通知。真实未解决审批仍只投递一次，SSH 审批保持即时投递，WSL 不读取 UNC 转录元数据。升级后旧 Codex Hook 会显示为部分安装，重新安装 Hook 即可补齐生命周期事件与信任状态。

### 会话历史内容排序与 Codex 标题

- 会话历史的对话、原文、过程、变更、工具、子任务视图支持按页签独立切换正序/倒序；倒序从最新消息/记录开始并按需向更早内容分页，排序偏好持久化后在重启、切换会话和重新打开历史时恢复。
- Codex 历史标题读取对应 `session_index.jsonl` 的 `thread_name`，覆盖 Windows 本地、WSL 与 SSH；手工别名和有效 AI 生成标题仍优先于该来源标题，索引缺失或失配时安全回退。
- 修复历史原文倒序下虚拟列表将原始消息索引误当作显示行索引，导致消息高度测量错位并出现内容重叠的问题。

### 历史会话 Markdown 渲染

- 修复历史会话中完整 `md` / `markdown` 源码围栏被当作代码块展示的问题；GFM 表格现在直接渲染为表格，普通代码块和嵌套代码围栏仍保持代码展示。
- 历史 Markdown 代码块的容器、标题栏和边框改用应用主题变量，浅色与深色主题切换后均保持可读；终端预览继续使用独立终端主题。

### 文件浏览器 Markdown 链接导航

- 修复文件 Markdown 预览将内部锚点交给 Tauri 页面导航、导致打开 `tauri.localhost/#...` 的问题；当前文档标题在对应预览内滚动定位，源码视图定位到标题行，不再修改应用 URL。
- 文件 Markdown 的源码与格式化预览支持 `Ctrl + 鼠标右键`打开链接，预览同时支持普通点击与键盘激活；HTTP(S)/邮件链接交给系统应用，相对文件、项目根路径和跨文件锚点在当前 Windows、WSL、SSH 或 Worktree 文件上下文内打开。
- 补齐中文、Emoji、重复标题、引用式链接、自动链接、链接图片、编码路径、项目越界、无效协议、缺失文件/标题以及切换文件时迟到导航等边界处理，并提供中英文错误提示。

### 修复文件浏览器右键菜单遮挡

- 文件浏览器右键菜单改用挂载到应用根级的主题化 Portal 宿主，并让菜单内容留在 Radix Popper 的正常测量流中，恢复对完整菜单宽高的边缘翻转与钳制；菜单在左/右停靠、合并/独立终端辅助面板及项目侧栏任意位置触发时均完整显示，右键目标行在菜单打开期间保持选中高亮，并保留现有终端面板配色、路径格式替换和键盘交互。

### Tauri 开发构建与缓存优化

- Tauri 开发 wrapper 增加 Rust 预构建阶段和耗时日志，Codex proxy 仍在 Windows 启动 Tauri 前准备，release、跨平台和自定义 target/profile/target-dir 行为保持不变。
- Vite 冷启动或依赖重新优化较慢时，开发服务探测会保留更长等待窗口，避免 Tauri 将尚未完成响应的 CLI-Manager 服务误判为端口冲突。

### 工作区背景铺满范围

- 终端背景设置新增“背景铺满工作区”开关；关闭时保持现有仅终端 Pane 显示背景图，开启时由主工作区唯一背景层覆盖侧边栏、Tab 区域和终端辅助面板。
- 开启工作区范围后复用现有透明度、适配、位置、模糊与暗化设置，XTerm 不再为每个 Pane 重复绘制图片；图片路径缺失或资源解析失败时安全回退为现有主题背景。默认关闭，关联 issue：Refs #248。
- 修复铺满模式下项目侧栏树节点、辅助面板内部和浅色主题应用标题栏的不透明 surface 遮住共享背景的问题；设置页与会话历史页保持原有不透明主题 surface，进入这两个页面时应用标题栏也不显示背景，历史统计页继续支持工作区背景透出。

### 终端辅助面板左右停靠

- 工作区布局新增终端辅助面板左/右停靠设置；合并与独立面板共用同一布局契约，默认保持右侧，操作工具栏会随辅助面板停靠到同侧外缘。
- 左侧停靠按终端中心到外侧反向呈现多个面板，保留面板顺序、宽度键、PTY Pane 和会话状态；resize sash、边框与宽度计算随方向切换，恢复默认只重置布局位置。关联 issue：Refs #248。
- 新增类似 VS Code 的标题栏布局控制：可直接显示/隐藏项目侧栏和终端辅助面板，并在“…”菜单中分别切换项目侧栏、辅助面板的左右停靠；右侧项目栏的分隔线、折叠箭头和宽度拖拽会随停靠侧镜像，操作工具栏与辅助面板同侧并位于外缘，支持组合为“操作栏 | 辅助面板 | 终端 | 项目侧栏”。隐藏辅助面板不会关闭已打开的具体面板，重新打开具体面板时会自动恢复区域显示。（Refs #248）

### 顶层 Workspan Tab 上下停靠

- 顶层 Workspan Tab 支持顶部/底部停靠，保持横向排序、拖拽、滚轮、重命名、关闭、溢出列表和菜单交互；默认顶部，切换只改变文档流位置，不重建 Pane 或 PTY。关联 issue：Refs #248。
- 底部布局让 Tab 栏与终端内容处于同一 flex 文档流，终端自动获得剩余高度；底部溢出列表向上展开，列表与关闭确认浮层带 viewport 边界保护，Pane 内 Session Tab 仍保持在各 Pane 顶部。
- 标题栏布局菜单支持直接显示/隐藏 Workspan Tab 栏、切换顶部/底部位置和恢复默认；隐藏仅移除 Tab 栏占位，Workspan、Tab 顺序和 PTY 会话保持挂载。当前没有可用 Workspan Tab 时，第三个快捷按钮及对应菜单项禁用并提示原因，避免点击无效。（Refs #248）

### Hook 系统通知自定义声音

- Windows 本地 Hook 系统通知支持选择、试听和清除全局自定义 WAV 声音；声音路径仅保存在本机，文件失效或播放失败时安全回退现有系统通知行为，不影响通知点击跳转、应用内 toast、任务栏提醒、第三方通知和 WSL fallback。
- 设置页“选择声音”按钮旁明确提示仅支持 `.wav` 格式，避免误选其他音频文件。
- 关联 issue：`Refs #239`。

### 修复 Codex 后台终端输出停滞

- 修复窗口隐藏、最小化或 WebView 暂停后，终端仍显示“已结束”但任务实际继续执行、输出直到重新打开才出现的问题：隐藏文档使用定时回退驱动 xterm 写入，恢复可见时重新调度；ACK 仍只在 xterm 写入回调完成后发送。
- daemon 不再因任一慢客户端未 ACK 而阻塞 PTY 输出生产线程；达到高水位时仅暂停该客户端的实时投递，输出继续进入既有 SessionBuffer/spool，ACK 降到低水位后按 sequence 顺序补发，保留队列与缓存上限。
- 补发时将 xterm checkpoint 快照与原始 live 帧严格分开；若有界缓存已经丢弃客户端游标之后的 sequence，不再把不完整后缀追加到现有终端，而是关闭该连接并沿用既有重连 `attach + replay_reset` 恢复；spool 回读也移出全局客户端锁，避免恢复大 backlog 时拖住其他会话。
- 关联 issue：Fixes #245。

### 启动恢复弹窗关闭行为

- 修复启动时恢复上次终端会话的提示弹窗会因误点击应用空白区域或按 Escape 提前关闭的问题；现在必须点击“恢复”或“不恢复”按钮后才会关闭并继续对应流程。

### Codex 状态栏提示

- Codex 状态栏支持当前官方项目及兼容别名，配置加载失败时将内部错误码替换为中英文可读提示，明确说明 `[tui].status_line` 项目兼容问题、检查位置和修正方式；加载中或加载失败时不再误显示“状态栏已关闭”，未知项目可保留在编辑器中移除。

### 侧边栏文件夹 Shell 与绑定路径

- 文件夹支持独立绑定路径与 Shell 批量修改；新建项目可继承最近的上级绑定路径，移入/移出文件夹时保持继承语义并在根层固化有效路径。
- 侧边栏不再绘制易错位的树形连接线；继承项目在项目图标左侧显示链式标记，继承文件夹则显示在折叠箭头左侧，均采用绝对定位避免移动现有布局。
- 清空文件夹绑定路径（包括切换为“继承父级”）时，如有后代节点依赖该路径，保存前显示影响范围；确认后将受影响后代固化为当前有效路径，取消则不保存。
- 文件夹绑定路径复用终端的 `check_paths_exist` 校验，路径不存在或不可访问时阻止保存。
- 项目新建/编辑时，若当前所处文件夹未绑定路径，点击禁用的“继承父级”选项会提示先设置该文件夹的绑定路径。
- 修复文件夹编辑的 Shell 批量范围误包含无关项目、清除绑定漏处理当前文件夹直接项目，以及删除分组后继承项目保留失效路径的问题；路径级联与 Shell 更新在同一 SQLite 事务中完成。
- 统一分屏、Worktree 历史、侧边栏终端启动与路径健康检查使用项目的有效继承路径，并移除误加入 npm 项目的 pnpm 锁文件。
- 备份与同步完整保存文件夹绑定路径和项目继承模式，同时兼容恢复旧格式备份。
- 兼容旧数据库或旧恢复数据中缺失 `bound_path` 的分组记录，避免侧边栏渲染和拖拽判定因直接调用 `trim()` 崩溃。
- 启动前修复旧数据库中缺失的文件夹绑定路径与项目路径模式列；新建目录失败时显示本地化错误提示，不再产生未处理的 Promise 异常。
- 子级目录不再显示继承路径的链式图标，保留原有路径继承逻辑。

### 修复 Grok Build 终端换行快捷键

- 修复 Grok Build 会话按下 `Alt+Enter` 无法换行的问题；本地 PowerShell、WSL 与 SSH 使用同一套按键决策，在设置中选择 `Shift+Enter`、`Ctrl+Enter` 或 `Alt+Enter` 时，匹配的换行组合键都会发送 Grok Build 所需的 `ESC + CR` 序列。
- 除已有会话、项目、终端标题和启动命令元数据外，补充识别当前终端中用户实际提交的精确 `grok` 启动命令，并仅在当前可见 TUI 输入提示仍存在时启用运行时兜底；避免普通 Shell 或相似命令误触发，不改变 Claude 的既有输入行为，也不修改 PTY/IPC 契约。
- 当 Grok/Codex 使用非对应的终端换行设置时，原生 `Alt+Enter` 不再被宿主按键处理器吞掉，交由 xterm 发送其 `ESC + CR` 组合；普通 Shell 与其他 CLI 的未匹配组合键行为保持不变。
- 关联 issue：`Refs #236`。

### 终端滚动位置快捷操作

- 终端存在可回看的历史输出且当前视口不在底部时，在对应终端 Tab 右下角显示 28×28 的底部跳转按钮；点击后回到最新输出位置并隐藏按钮。
- 按钮与字号控件垂直排列，滚动状态按终端实例独立维护，兼容终端 Tab、分屏和多会话；按钮提示与无障碍标签支持中英文。
- 新增终端滚动快捷键：`Ctrl+End` 跳转到底部，`PageUp` / `PageDown` 按可视区域翻页；仅作用于普通缓冲区，全屏 TUI 的 alternate buffer 仍接收原生按键。

### AI 进展时间轴展开/收起

- 修复 AI 进展侧栏时间轴无法收起最后一个展开轮次的问题；每个对话轮次现在可独立展开或收起，允许多个轮次同时展开，也允许全部轮次保持收起。

### SSH 终端 Host 级图片与文件粘贴

- SSH 终端仅需当前会话的 SSH Host/远程目录和已安装 Agent，不再要求绑定登记的 SSH 项目；Ctrl+V、右键粘贴和文件拖放均按当前会话上传，文本粘贴保持不变。
- SSH Host 新增可选远程附件父目录；留空使用 Agent 默认缓存目录，配置后由 Agent 在该目录下创建隔离的 `cli-manager-ssh-agent/attachments` 子目录。
- SSH Agent 升级到 `0.1.11` / protocol `1.12`，新增 `fileAttachCustomRoot` 能力；旧 Agent 继续支持未配置目录的默认缓存，配置自定义目录时明确提示升级。

### SSH Host 远程附件传输

- SSH Host 列表不再展示认证方式徽标；认证方式编辑、连接测试和 OpenSSH 实际认证行为保持不变。
- 每个 SSH Host 新增 SFTP 风格远程文件面板：左侧默认打开 Windows/macOS 桌面并展示本地文件列表，复用文件浏览器图标，支持进入子目录、返回上级、刷新、手动输入或选择本地目录，以及点击文件加入上传队列；右侧展示当前远程目录下的文件和子目录，同样复用文件浏览器图标，支持进入子目录、返回上级、刷新及手动输入远程路径，左右列表固定高度并在内容超出时滚动。上传不要求关联 SSH 项目或活动终端。
- Host 面板上传到当前配置的远程上传目录，不再创建 Host/session/UUID 隔离子目录；终端粘贴仍保持 Agent 管理的隔离附件空间，避免改变终端附件安全边界。
- SSH Agent 升级到 `0.1.12` / protocol `1.13`，新增 `filePut` 直传能力；旧 Agent 会明确提示升级，不会回退为终端附件协议或把本机路径发送到远端。
- SSH 项目文件浏览器新增 SFTP 入口并复用 Host 附件面板；远程文件支持下载到用户选择的本地路径和确认后删除，目录仅允许删除空目录，Agent 升级到 `0.1.13` / protocol `1.14`，新增 `fileGet` 分块下载与 `fileDelete` 能力。
- 远程目录新增文件夹选择器入口；可通过远程目录列表进入子目录、返回上级并选择当前目录作为上传目标，保留手动输入远程路径方式。
- 修复 SSH Agent 发布测试中 `ATTACHMENT_NAMESPACE` 未导入导致 `0.1.11` CI 构建失败的问题。
- 修复 SSH Agent 原地升级后 SFTP 删除仍沿用旧 bridge 能力缓存的问题；检测到能力缺失时会精确失效对应 bridge、重新握手并最多重试一次，旧 Agent 仍保留明确的升级提示。

### 修复通用配置误判敏感字段

- 修复通用配置在不含任何密钥时仍提示“通用配置不能保存 API 密钥或其他敏感字段”的问题：原校验按字段名子串匹配 `token`/`key`/`secret`/`password`/`credential`/`authorization`，把 `model_auto_compact_token_limit`、`requires_openai_auth` 这类普通 CLI 选项当成密钥拒绝。
- 通用配置现在只做格式校验：Claude 必须是 JSON 对象，Codex/Grok Build 必须是合法 TOML；格式正确即可保存，密钥是否写在通用配置里由用户自行决定，密钥管理区仍是推荐位置。
- 通用配置的读取与保存不再脱敏，编辑器原样回显已保存内容，避免字段名带 `token`/`key` 字样的普通配置项被替换成 `[REDACTED]` 后再次保存时把占位符写进配置。供应商完整文档编辑器和生效配置预览的脱敏与密钥管理边界保持不变。
- 关联 issue：`Fixes #241`。

### 修复配置编辑器光标跳到文档末尾与快速输入错位

- 修复通用配置等 Monaco 配置编辑器在连续快速输入时光标突然跳到文档最后一行、以及字符错位（如输入 `12345` 得到 `"124"35`）的问题：`@monaco-editor/react` 的受控同步会在 `value` 与模型不一致时整篇替换并 `forceMoveMarkers`，而设置页每秒轮询失败切换状态导致 React 提交的 props 可能落后模型若干次按键，每次落后都整篇改写一遍，选区被推到末尾、恢复后的光标偏移又把后续字符插到错位置。
- 配置编辑器改为自行接管受控值同步：按发出顺序记录已吐出但尚未回灌的值，父组件回灌其中任意一个（无论落后几次按键、是否因批处理跳过中间值）都只做确认、不回写模型；只有真正的外部替换（刷新、保存回填、切换供应商/文档、生成配置）才写模型，并保留恢复选区与横纵滚动位置，只读预览刷新时也不再跳回顶部。
- 编辑器选项与变更回调改为稳定引用，设置页的每秒轮询不再反复重建 Monaco 内容变更订阅和重下发编辑器选项。
- 影响范围：通用配置、供应商专属配置、完整文档编辑器、生效配置预览与 Header/Body 覆盖编辑器（共用同一编辑器组件）。

### 修复内置赞助供应商删除不生效

- 修复设置 → 供应商目录中删除内置的 Fluxion AI 供应商（Claude / Codex / Grok Build 三个类型）看起来「删除失败」，并把该供应商的启停、排序、API 请求 URL 等自定义状态一并恢复默认的问题。删除本身是成功的：内置供应商的种子写在 `providers.db` 初始化里，而初始化会在**每次打开连接**时运行，所以删除后紧接着的目录刷新就用默认名称、URL、meta 和「排到最前」的 `sort_index` 把它整行重新插了回来。
- `providers.db` 的 `settings` 新增 `builtin_provider_dismissals.v1` 退订登记（`{"schemaVersion":1,"items":["<appType>:<providerId>"]}`）：删除内置供应商时在同一个事务内写入退订，之后的初始化跳过已退订的条目，删除结果跨刷新与重启都保持。退订按 CLI 类型独立记录，删除 Codex 的内置项不影响 Claude / Grok Build 的内置项。
- 种子对仍然存在的内置供应商继续使用 `INSERT OR IGNORE`，改名、排序、停用、加密钥等既有自定义不会被覆盖；用户自建供应商的删除路径不写退订登记，行为不变。退订记录无法解析时按「没有退订」处理，一条脏设置不会永久堵住内置供应商种子。
- 删除内置供应商是永久操作（同一 CLI 类型不会再自动出现），需要时可手动新增同名供应商。
- 关联 issue：`Fixes #242`。

## [1.3.10] - 2026-09-10

- 电脑 Web 左侧目录树保留常驻显示，文件夹分组与 Worktree 节点默认折叠，按需点击展开；手机项目树抽屉保持原交互。

### Web 热部署缓存回放黑屏

- 修复 React StrictMode 探测挂载提前消费终端缓存、随后卸载丢弃未绘制输出的问题；订阅延迟到微任务，取消的挂载不消费回放。新增预缓存输出的严格模式回归测试。此项不代表安装版尺寸异常已完成修复。

- Web 手机终端切换标签时在可见布局完成后重绘完整 xterm 画布，修复 Safari 隐藏标签切回后内容空白；手机项目抽屉首次打开时默认收起分组和 Worktree 分支。
- Web 开发代理支持显式后端 Origin，方便通过局域网/虚拟组网地址在真机上实时验证前端，同时保留后端浏览器 Origin 校验。

- Web 终端切换/桌面控制权往返后重新计算显示与网格，避免隐藏标签沿用旧尺寸；保持显示设置不改变桌面 PTY 尺寸。
- Web 图片等待主机保存完成，再由原终端按当前粘贴模式提交路径；主机失败、窗口关闭或断线时显示失败，不再把接口受理当成附件完成。需同步升级桌面程序。

- Web 手机回归修复：手动字号/适合宽度的超高终端可双向滚动，字号变化保持底部位置，滑到底部同时定位历史和显示区域；不修改共享 PTY 行列。
- Web 图片选择直接使用原生文件控件，补齐提交中/已提交/失败提示；手机图片使用兼容解码和有界多轮压缩，无法解码时明确提示。
- Web 返回设备列表不再关闭终端，同一设备重新进入保留标签及选中状态；标签 × 仍只关闭指定会话。

- Web 审批输入后同步更新桌面 Hook 提醒状态；无其他待处理提醒时清理任务栏闪烁。
- NSIS 安装/卸载使用原生位数 PowerShell 清理进程；无法核实进程路径时阻止继续卸载，避免留下运行中的程序。

- Web 手机终端：收起操作栏时同步收起底部导航并释放输入区；桌面 Web 恢复图片粘贴，手机端新增图片上传按钮。
- Web 设备列表：阻止历史回放重新追加已删除设备，设备类型徽标改用正常分隔符。


- Web 手机终端：移除重复的项目名/工作目录提示；辅助操作栏支持收起并记忆选择，收起后仅保留终端右下角展开按钮，释放更多终端显示高度。

- Web 手机辅助栏：四个方向键合并为可展开的十字方向盘，连续按键保持展开且保留输入焦点；Enter 固定在最右侧，其他辅助键可横向滚动，切换终端或断线收起方向盘。

- Web 手机项目树：顶部新增常驻文件夹按钮，点击展开现有项目/Worktree 目录树，支持选择并新建终端；新终端运行后收起，空终端仍可进入，离线可浏览但禁用启动，电脑 Web 侧栏保持原布局。

- Web 手机终端：隐藏占空间的完整终端状态卡，改为标签下方紧凑显示当前项目与工作目录；辅助键栏新增标准 ←/↑/↓/→ 方向键，弥补部分手机系统键盘缺少终端方向键。

- Web 终端识别：状态卡按当前终端标签显示项目名称和完整工作目录，手机端长路径自动换行且可选中复制；目录仅在登录并通过设备归属校验的工作区响应中返回。

- Web 手机适配：主终端与子代理宽屏左右各半、窄屏上下各半并可收起；工作台跟随浏览器可见视口，新增主动打开键盘、备用文本输入及 Enter/Tab/Esc/Ctrl+C，避免手机切换会话自动弹键盘。键盘高度依据浏览器能力估算，不承诺识别无几何信息的浮动键盘。

- Web 显示设置：终端右上角新增字号滑块/加减、Ctrl+滚轮、手动/适合宽度/完整显示、显示区域宽高滑块和恢复默认；参数仅保存在当前浏览器并同步标签，放大超出时可滚动，不由显示参数触发共享 PTY 行列调整。
- 兼容性：设备 Web 协议升级为 4，本机 Web daemon 协议升级为 9；独立部署的 Web 服务需与桌面端同时升级。旧服务会拒绝新版设备连接，避免将仅工作区更新误处理为空历史覆盖。

- Web 终端：桌面镜像按宽高完整适配，默认字号不放大；桌面子任务分屏收窄主终端时不再出现巨字，取消 CSS transform 避免鼠标定位偏移。Web 接管时恢复正常字号并按容器调整网格。
- 终端协议：Web 镜像不再回复设备/状态查询，桌面保留唯一应答；按会话输出序号区分首次启动握手与重复历史，避免恢复时出现设备应答字符残片。
- Web 子任务：同步桌面真实子代理转录、结束及移除状态，提供独立只读面板、多任务切换、Markdown 和中英文状态；窄屏可收起，内容限长并提示截断。

## [1.3.9] - 2026-09-10

- Web 终端渲染：按桌面可见视口确定尺寸所有权，隐藏视口不再覆盖 Web 尺寸；宽屏显示保留固定滚动条宽度，回放保留历史网格变化。
- Web 输出：事件唤醒发送、复用已鉴权本地连接、多会话公平调度；新增本机最大批次 96（默认）/256/512 KiB 设置，小消息不等待满批。拥塞采用有界背压并保留错误反馈容量。
- Web 恢复与光标：分片增加起止标记，原帧收齐后绘制，避免半帧断线续传重复；取消光标闪烁，Codex 显示光标延迟确认，隐藏标签不抢焦点。
- 安装与卸载：NSIS 在覆盖安装和卸载前按当前安装目录精确停止主程序、Web/PTY daemon、proxy 与 ConPTY helper，保留用户数据，不按名称误停其他安装副本；Web daemon 协议升级为 8。
- 安装资源：修复 ConPTY 多架构文件被通配映射到同一路径而覆盖的问题，保留 x64/x86/ARM64 子目录，与运行时加载路径一致。

- 网络访问：增加显式受信任内网 HTTP/WS 配置、网卡选择、独立浏览器域名/二维码地址；指定组网网卡同时保留本机设备回环通道，兼容 HTTPS 反向代理。
- 修复普通 HTTP 环境下 UUID API 不可用导致 Web 菜单请求未发出；浏览器内接入重命名、克隆、历史/文件入口和删除确认，桌面专属操作明确禁用。
- 修复工作区快照并发写入 SQLite 时的锁升级失败，存储错误与格式错误分别报告。

- Web 首次连接及重连同步桌面已有终端清单；桌面关闭窗口后同步移除网页标签，刷新和断线不关闭进程。
- Web 标签使用桌面同款 CLI 图标和圆角样式，移除重复项目标题；保持桌面控制的终端列数，通过显示缩放适配网页可用宽度。


## [V1.3.8] - 2026-08-21

### 侧边栏底部同步状态单行显示

- 侧边栏底部的同步状态文案（如“未配置”）不再换行成两行：云图标固定不压缩，文案强制单行，宽度不足时以省略号截断，完整内容仍可通过悬浮提示查看。
- 底部工具栏的四个图标按钮不再参与收缩，避免挤压同步状态文案的可用宽度。

### 会话历史编辑与批量选择

- 修复会话历史批量选择入口与消息级多选回归，保留会话列表和详情页的本地化选择操作。
- 修复编辑/删除消息后历史 V2 索引仍返回旧快照的问题；目录变更会在读取前同步刷新，并对源文件指纹做新鲜度校验，刷新后立即显示持久化结果。
- 修复手动刷新历史索引后仍保留已删除会话详情快照的问题：当前会话会重新加载，已不存在的会话会自动清空详情。
- 修复 V2 详情将会话事件时间误用为文件并发校验时间导致编辑/删除持续提示“文件已变化”的问题。
- 增大历史消息编辑框的默认及最大高度，长文本编辑时可查看更多内容并减少滚动。
- 历史消息编辑框改为按文本内容自动增高，长文本编辑时与阅读态保持更接近的可视高度。
### 终端预览面板独立主题

- 设置 → 终端 新增「预览主题」区块：可以让终端右侧的预览类面板跟随终端主题（默认），或从终端主题库里单独挑一个预设。作用范围为 Markdown 预览（小眼睛）、子代理转录、会话回放与终端内 Git diff 查看器；终端本体、终端 Tab、统计/供应商/系统资源等状态面板与 Statusline 预览不受影响。
- 「终端主题库」与「预览主题」共用同一套预设网格组件（分组、搜索、色板卡片、当前徽标），终端主题库原有的浅色/深色/跟随系统分段与 auto 特例行为不变。
- 预览主题的明暗判定、面板 CSS 变量作用域统一收敛到一处解析器：面板自己不再各判一套明暗。切换设置即时生效，不需要重开面板；分屏下多个预览面板表现一致。
- 独立主题下代码块高亮明暗跟随预览主题；会话回放的转录改用终端代码主题时显式保留「预览」链接行为，不会变成直接打开外链。跟随终端时保留终端自定义文字颜色覆盖，独立主题则使用预设自身前景色。
- 该设置持久化在本地偏好并归入 WebDAV 同步的 `preferences` 类；同步回灌或手改出的未知/失效预设 id 会自动回退为「跟随终端」。

### 浅色终端擦除 Claude / Pi 的黑色背景块

- 浅色终端主题下，Claude Code 与 Pi 发送命令后残留的黑色（深色）背景块会被强制擦除：按 xterm 单元格实际渲染色判定，RGB 与 256 色/ANSI 调色板背景都按当前终端主题解析，只清除接近中性的深色背景（相对亮度 ≤ 0.28、色度 ≤ 96），彩色徽标、diff 标记和浅色选中高亮保持原样。
- 该擦除按会话身份加主题明暗生效（浅色主题 + Claude/Pi 会话），不再依赖 TUI 欢迎横幅的可见性锁存——横幅滚出可视区后黑块依然会被清掉；深色主题、Codex 与普通 Shell 会话的渲染行为不变。
- 同一行深色单元格少于 4 个时保留，避免误清 TUI 自绘块状光标；整行大面积反显（inverse）仍按既有规则清除，孤立反显单元格保留为软件光标。前景色不做清除，浅色主题的 `minimumContrastRatio: 6` 会自动把原本贴在深色块上的浅色文字调回可读对比度。

### 修复文件浏览器残留拖拽预览导致前端类型检查失败

- 文件浏览器侧边栏在拖拽预览逻辑迁入共享 Hook 后残留了一段引用已删除局部状态（`dragPreview` / `Portal`）的 JSX，使 `tsc` 报 11 个错误、
pm run build` 无法通过；该死代码已删除，拖拽预览仍由 `useTerminalFilePointerDrag` 统一渲染。

### 供应商面板不可入队过滤与固定头部

- 终端右侧供应商面板的「路由状态」卡片新增第三个开关「展示不可入队」，位于「自动故障转移」下方，**默认关闭**：关闭时供应商列表不再展示状态为「不可入队」的供应商（即未就绪且未熔断的那一档），打开后恢复完整列表。该开关是纯视图过滤，不写入数据库或路由配置，也不改变故障转移队列成员、目录顺序与 `#N` 优先级编号——队列提交与拖拽重排仍按全量供应商计算，因此隐藏行不会被踢出队列，也不会触发 `provider_reorder_mismatch`。
- 过滤只作用于「不可入队」这一档状态：已熔断与半开供应商有各自的状态标签，始终展示；当前正在生效的供应商即使未就绪也始终保留，避免面板看起来没有当前项。列表标题右侧的计数在存在隐藏项时显示为「可见数/总数」；全部供应商都被过滤掉时提示打开该开关，而不是复用「暂无可用供应商」空态。
- 供应商面板的「CLI 类型」分段控件、「路由状态」卡片与「供应商列表」标题行改为固定区域，只有下方供应商列表滚动，滚动列表时上方内容不再跟着上移；面板级错误提示同样移入固定区域，不会随列表滚走。

### Git 变更文件和目录拖放到终端

- Git 变更面板中的文件和目录行（文件覆盖已修改、已添加、已删除、重命名、冲突和未跟踪状态）现在可以直接拖放到应用内终端；同一项目或 Worktree 仍插入既有 CLI 相对路径，跨项目、Worktree 或 SSH 根目录时自动插入来源仓库的绝对路径，目录保留尾斜杠。
- Git 树与文件浏览器复用同一套指针拖拽、预览、终端投递和拖后点击抑制逻辑；暂存、丢弃、删除等行内操作按钮保持原有点击行为，不会被当作拖拽手柄。

### 非 Git 目录的 Git 变更面板空态

- 打开的目录不是 Git 仓库时，Git 变更面板不再把 libgit2 原始错误（`不是 Git 仓库或无法访问: could not find repository at '...'; class=Repository (6); code=NotFound (-3)`）当成提示语铺满面板，改为显示图标 + 「当前目录不是 Git 仓库」+ 初始化提示的友好空态；WSL 项目也不再显示裸错误码 
ot_git_repository`。
- 后端 `git_get_changes` 的 native/libgit2 链路现在遵守既有稳定错误码合约：libgit2 `NotFound` 映射为 
ot_git_repository`，所有权误判、权限不足、仓库损坏等真实故障保留原始错误并继续按原样提示，不会被伪装成友好空态。SSH Agent 的 Git 错误映射同步识别该场景（需要更新远端 Agent 后生效）。
- 顺带修好文件浏览器的非 Git 负缓存：Windows 本地非 Git 项目此前因为拿不到稳定错误码而每次刷新都重复查询 Git 状态，现在与 WSL 链路一致只探测一次。
- Git 推送、拉取、Fetch、切换分支等操作在非 Git 目录失败时，toast 也改为「当前目录不是 Git 仓库」而不是原始错误串。

### 内置 Live Server

- 本地项目与 Worktree 的 `.html` / `.htm` 文件右键菜单新增“使用 Live Server 打开”，覆盖普通文件树、文件搜索和代码搜索结果；使用系统默认浏览器打开，项目根右键菜单可显式停止当前服务。SSH、WSL 与非 HTML 文件不显示可执行入口。
- Live Server 由应用内 Rust 后端直接提供，不调用 
px`、Python、VS Code 或全局命令。同一项目根复用动态端口，不同项目独立运行；项目文件变化通过 250 ms 防抖 watcher 推进版本，浏览器内注入的客户端在正常本地文件系统条件下于一秒内自动刷新。
- 服务仅绑定 `127.0.0.1`，校验精确 Host、请求方法、相对路径、规范化根目录与 canonical containment；拒绝路径穿越、反斜杠、非 HTML 入口、缺失目标及 symlink/reparse 越界，不生成目录列表。应用退出时统一关闭监听器与 watcher。

### 历史会话智能命名自定义 Prompt

- 设置 → 会话历史 → 历史会话智能命名新增一份全局、本机保存的自定义 Prompt 编辑器。保存非空内容后，后续手动和自动标题生成会将其作为所选 Native Provider 的系统指令；清空或“恢复内置默认”立即回退既有内置标题指令。
- Prompt 会移除首尾空白，并限制为最多 4096 个 UTF-8 字节且不得包含 NUL 字符；设置页在保存前给出中英文错误提示和字节计数，手工修改的无效本地设置也会安全回退默认值。
- Prompt 保存完成后会显示本地化成功提示，写入期间按钮显示加载状态并阻止重复提交；写入失败不会误报成功。
- 标题候选消息仍由程序独立提取并作为 Provider 的 user/input 发送，不新增 IPC Prompt 字段、数据库迁移或 Provider 协议分支；该设置继续排除在设置同步之外，日志不记录 Prompt 或候选正文。
- 生成智能标题的 Tauri command 改为异步响应路径，Provider 请求等待不再由同步 `block_on` 占用 IPC handler，数秒的模型响应期间应用界面仍可交互；点击后会立即将对应会话标为生成中，详情按钮显示加载图标并禁止重复触发，列表同步显示进度。
- 正式版与 
pm run tauri dev` 按设计共享本机 SQLite 时，智能命名的预留/落库事务会先获取写锁并最多等待 15 秒，避免读后写竞争被误报为 Provider、模型或网络故障；耗尽等待后返回稳定的“本地历史数据库正忙”类别和本地化提示。

### Grok TUI 鼠标交互

- 恢复全屏 Grok 等启用终端鼠标协议的 TUI 直接接收普通点击与拖动，不再要求按住 Alt；宿主文本选择改回标准终端行为（Shift 拖选）。OSC 52 本机剪贴板路径保持不变。（Refs #228, #212）

### 侧边栏项目树可读性

- 项目行的终端数徽章现在按 CLI 工具着色：Claude Code 橙色、Codex 绿色、Gemini CLI 紫色，其余工具保持默认蓝色。徽章取 `resolveCliToolIconKey` 归一化后的图标 key，`cli_tool` 存的是自由文本命令（可能带参数），此前无法匹配到已有配色，所有圆点都是同一个蓝色。
- 分组行新增项目数徽章：统计含子分组递归、不计 Worktree，超过 99 显示 `99+`，折叠分组后仍能看出规模。统计口径与折叠侧边栏窄条徽章统一为 `countProjectsInNode`，避免两处各写一份递归；该徽章不带工具色圆点，与项目行的终端数徽章在视觉上区分。
- 外观列增加缺列自愈：每次打开数据库前的 `db_repair_known_migration_drift` 会检查 `groups` / `projects` 的 `icon`、`color` 列与 migration 34 的登记状态是否一致 —— 无论 migration 34 是否已登记，缺列都会先补齐；版本未登记时按同一 checksum 补登记，避免 sqlx 重放 `ADD COLUMN` 撞 `duplicate column name`，修复项目列表外观标记时报 
o such column: color`。已登记旧版外观 migration 33 的数据库会先补齐远端的路由用量诊断字段，再校正 v33 登记并补记外观 migration 34，避免更新后因 checksum 冲突无法启动。
- 分组与项目新增外观标记（migration 34，`groups` / `projects` 各增加 `icon`、`color` 两列，默认空串）：颜色只存 10 色调色板 token 不存任意 hex，图标可存单个 emoji（含 ZWJ 组合、旗帜、CJK 单字）或内置图标 key。**未设置时不做任何自动配色**，节点跟随统一的系统色，只有用户显式设置才改变。调色板亮/暗主题分别取值，10 色对 `#ffffff` / `#141414` 的非文本对比度均 ≥ 3:1（实测 3.30–11.04）。写入路径做归一化，非法颜色一律落成空串，不写脏值进库；新建分组时外观随同一条 INSERT 落库，修改外观只更新单行的 `icon`/`color` 列。
- 外观标记有两个入口且共用同一面板：新建分组内联行的图标位（点开快选，不点直接回车仍是一步建组）、分组/项目右键菜单「外观标记」（菜单内内联展开）；项目新建/编辑/克隆弹框不再显示该项，编辑项目也不会覆盖原有标记。点击紧凑标记输入框会打开本地 Emoji 15 数据直接渲染的选择器，提供搜索、九个可切换分类和原生可见滚动条；同时增加离线可用的飞书、小红书、哔哩哔哩品牌标记。自定义输入仍可用且不再显示“1 个 emoji 或字符”占位提示。项目与分组行设置颜色后均显示左侧细色条，默认没有任何多余竖线；显式颜色也会作用于单色图标。折叠侧边栏窄条图标同样跟随。emoji 与 CLI 品牌图标自带颜色，运行态背景（`data-status`）语义不被覆盖。Worktree 行保持既有的绿色身份，不继承项目颜色。
- 侧边栏右键菜单按实际尺寸在视口四边翻转并钳制；展开外观面板时保留原菜单位置，只有确实放不下才收敛并内部滚动，避免点击外观编辑后菜单跳到窗口顶部。Emoji 选择器优先向右弹出并按视口边缘自动翻转/位移；不再在 Radix 弹层内命令式挂载异步 Emoji Mart Web Component，避免其连接生命周期被右键菜单重渲染中断而出现空白。分类按钮由 React 状态直接驱动，滚动容器使用应用样式的原生滚动条，避免内容被裁切、无法切换分类或无法下拉。
- History 与 Stats 的项目树接入同一份外观解析：同一分组/项目在侧边栏、History 侧栏、Stats 项目筛选三处的颜色与图标完全一致，全仓只有一份调色板实现。Stats 的项目图标此前走 `inferVendor` + `VendorIcon`，是三处里唯一的第三种图标口径，现已统一为 CLI 工具图标。
- 外观标记纳入 WebDAV 备份与恢复往返：`groups` / `projects` 的导出列与恢复插入列同时加入 `icon`、`color`，并同步更新后端 `BACKUP_RESTORE_INSERT_COLUMNS` 白名单 —— 该白名单是精确前缀匹配，只改一侧会让整批恢复在 `BEGIN IMMEDIATE` 事务里全量回滚。恢复语句顺序与外键语义未变，分片行数按列数动态计算仍在单语句 30000 参数预算内。旧版本快照缺少外观字段时恢复不报错，缺失或非法值落空串退回系统色；恢复对话框在选中"工作区"域时提示外观标记会被快照覆盖。数据形态变化会让升级后首次自动备份重新上传一次（内容哈希改变），属预期。

### 供应商弹框统一维护密钥与模型选择

- 新增/编辑供应商弹框的「高级选项」中加入「API 密钥」字段，密钥、模型回到与 baseUrl 同一个弹框内维护，不再需要「先保存供应商 → 重开详情 → 切页签 → 加密钥 → 激活」这条五步链路（issue #214）。密钥输入框占满整行以便完整显示，多密钥时通过输入框内的小图标菜单切换。
- 新增供应商时填写的密钥随供应商一并创建并自动激活，成为该供应商的第一个密钥；密钥**非必填**，留空则只创建供应商，保留「先建壳、后补密钥」的用法，此时仍会带出详情弹窗引导去「API 密钥」页签补配。
- 编辑供应商时密钥输入框回显当前激活密钥的明文，右侧下拉框可切换要查看/编辑的密钥。切换**只改查看对象、不改激活状态**，激活项仍在「API 密钥」页签中调整；密钥值未发生变化时不会写回，不会无谓地把供应商推进「密钥已变更，请重新预览并应用」状态。原本没有任何密钥的供应商在编辑态填入密钥后，会补建并激活第一个密钥。
- 「获取模型」不再要求供应商已落库且已有激活密钥：表单里填了密钥就能直接拉取 `/v1/models`，新增供应商时即可使用。该临时密钥仅用于当次请求，不写入数据库，也不会随调试日志（`CLI_MANAGER_DEBUG=1`）落盘。不填表单密钥时行为与此前一致，仍从激活密钥取。
- Claude 的默认兜底模型由自由输入框改为带建议的输入框，与上方五个角色模型（Sonnet / Opus / Fable / Haiku / Subagent）一致；供应商的模型字段同样改为带建议输入。
- 模型候选来源按优先级取用：`/v1/models` 拿到结果时**只展示接口返回的模型**，不再把本地维护的模型拼进同一个下拉，避免分不清哪些是该供应商真正支持的；接口没调过、调失败或返回空时，才回退到「当前已配置 → 模型价格表 → 其他供应商在用」三级本地候选并分组展示。价格表候选按 CLI 类型粗筛，筛不中时给出整表而非空列表。任何时候都允许直接输入不在候选中的模型 ID。
- 修复模型下拉在字段已有值时只显示当前这一条、无法直接改选其他模型的问题：输入框现值命中候选时展示全部候选，只有用户真的键入新内容才按子串过滤；过滤结果为空时同样退回展示全部，避免已配置模型不在接口返回列表中（自建/聚合站常见）时点开只看到空下拉。
- 候选列表中的模型一律不带 `[1M]` 后缀，长上下文仍由各角色行独立的 1M 勾选控制。
- 修复取模型失败时真实原因被掩盖的问题：此前后端在检查 HTTP 状态**之前**就解析响应体，而 401/404 的响应体常是 HTML 或非标准 JSON，解析失败会抢先报「响应无法解析」，把真正的 401/404 藏起来。现在先判状态再解析，HTTP 错误按实际状态码返回。
- 修复取模型结果跨供应商串数据：承载表单的弹框是常挂载的（Modal 关闭时组件不卸载），此前拉到的模型列表会一直留在内存里，导致在 Grok 供应商拉取过模型后，切到 Claude 新建或编辑供应商时下拉框里已经带着 Grok 的模型，且仍挂着「接口返回」的分组名，等于把别的供应商的结果冒充成当前供应商的。现在切换 CLI 类型、切换供应商、修改 API 地址或重开弹框都会显式失效该列表；并为取模型请求加入代际守卫，失效后回来的在途响应不会再把旧地址的结果写回。
- 取模型失败新增可排查的诊断日志：`warn` 级别记录 CLI 类型、HTTP 状态与截断后的响应体（供应商真正的拒绝原因通常只在响应体里），不需要开 `CLI_MANAGER_DEBUG` 即可看到；`debug` 级别额外记录实际请求的 URL、使用的认证请求头、API 格式、认证字段、密钥来源（表单临时密钥或已激活密钥）以及密钥指纹与长度，用于比对同一地址在不同 CLI 类型下的请求差异。密钥只记首尾各 4 位的指纹，长度不足 12 位时全部隐去，日志不含明文密钥。
- 取模型失败不再一律显示同一句「获取模型失败」：按原因区分地址未填、密钥未填或未激活、密钥含非法字符、请求未送达、响应非 JSON、返回成功但无模型，以及 HTTP 401/403（密钥被拒）、404（接口不存在，并提示完整端点需开启「完整 URL」）与其他状态码；未知错误码原样附在提示中便于排查。

### 文件浏览器忽略项淡化显示

- 移除文件树底部的「已折叠文件: N」聚合行：命中 `.gitignore`、内置默认规则、默认折叠目录名或手动忽略的条目不再被抽离到独立分组，一律按正常文件树层级显示在自身父级的原位，排序不变（issue #227）。
- 忽略态改用整行降低透明度表达，文件名、图标与 Git 状态徽标一起变淡；淡化沿子树继承，展开一个淡化目录后其全部后代同样淡化。被淡化的行在悬浮或选中时提亮，避免透明度吃掉选中高亮反馈。
- 原先被直接隐藏、在文件树中无法找到的忽略文件（如 `*.log`、`.DS_Store`）恢复可见，以淡化态显示。
- `.git`、`.hg`、`.svn` 元数据继续不在文件树显示；按名称匹配且不限条目类型，因此 git worktree 目录下 `.git` 为文件时同样不会出现。
- 文件搜索结果与代码内容搜索结果沿用同一套淡化判定，不再出现「文件树里淡、搜索结果里亮」的表现割裂。
- 右键菜单「忽略 / 取消忽略」保留，语义从"移入折叠分组"变为"标记为淡化"；按项目隔离的持久化与 `.gitignore` 运行时变更重载均不受影响。

### 文件预览、自动刷新与 Markdown Diff

- 修复文件编辑器 Markdown 渲染预览的 Ctrl + 滚轮缩放：预览根节点现在消费现有字号状态，8–32px 调整会立即覆盖渲染器固定的 `text-xs` 字号；源代码编辑模式保持原有 Monaco 缩放行为。
- 修复文件浏览器已打开文件在隐藏侧栏后不再刷新的生命周期问题：本地 watcher、WSL watcher 失败后的 15 秒轮询、焦点/可见性补刷已迁移到 App 常驻控制器；干净文件自动重读，未保存草稿继续保留。
- SSH 项目已打开文件新增上下文就绪后的 15 秒静默轮询与焦点补刷；自动检查复用现有单飞刷新和远端只读 RPC，不创建重复后台操作，也不会回退到本地文件命令。
- 修复 Git Diff 中 Markdown 表格被拆成多行的问题：将 Refractor 语法 token 限定为 Diff 代码单元内联显示，避免 `token table` 与 Tailwind `.table` 工具类冲突；统一/分栏和换行/不换行模式均保持一条 Markdown 源行对应一条 Diff 行。
- 文件编辑器已打开的普通文件标签新增与终端 Tab 一致的终端主题右键菜单，可关闭当前、其它、左侧或右侧文件；批量关闭会在目标包含未保存内容时一次确认，保存仅处理目标脏文件，固定 Git Diff 标签和终端专属的新建、复制、分屏等操作均不受影响。

### Grok Build SSH CLI/Hook 与本地历史删除

- SSH 主机“CLI 集成”新增 Grok Build，支持 `$HOME/.grok` 默认根、项目级覆盖、非空有效覆盖根的 `GROK_HOME` 安全注入，以及远端 Hook 的检查、事务预览、安装和卸载；空根保留远端原生环境。Grok 仅作为 CLI/Hook source，远程历史继续只支持 Claude Code 与 Codex CLI。
- SSH Agent 升级到 `0.1.10`、协议保持 `1.11`；远端规划 `hooks/cli-manager.json` 的 11 个 Grok Hook definition，并写入 `config.toml` 的 `compat.claude.hooks` / `compat.cursor.hooks = false` 隔离，不调用 Grok CLI doctor。Grok installation record 不生成 history candidate 或历史 metadata，旧 Agent 不支持 Grok 时显式返回真实错误。
- 本地与 WSL 的 Grok 历史删除会备份 `updates.jsonl`、`summary.json` 与 `signals.json` 后移除整个会话目录；路径必须落在 Grok history home 内且不能是 home 本身，会话 ID 在删除和 `grok --resume` 前执行字母数字、`_`、`-` 白名单校验。失败不会声称成功。WSL UNC 用 `wsl.exe find` 发现 `updates.jsonl`，不回退宿主递归；命中必须带 workspace 与 session 两层目录，不用宿主 `Path` 解析 Linux 路径。历史根优先历史来源设置，其次 Hook 配置目录下的 `sessions`。

### Grok Build SSH Hook 配置保护

- 修复 SSH Agent 安装 Grok Hook 时覆盖 Claude/Cursor 兼容 Hook 配置后无法恢复的问题：仅对实际需要隔离的值写入带当前 installation id 的原始状态 marker；卸载只还原同一安装实例仍持有的 `true` 或缺失值。用户预先关闭的值、另一安装实例的标记、用户后续手动修改、其他兼容配置和注释均保持不变。

### SSH Agent 新版本检测

- SSH 主机「CLI 集成」打开时自动检查 `cli-manager-ssh-agent` 的签名发布版本（优先安装包内置，不建立 SSH 连接）。若已记录或最近检测到的远端版本更旧，展示可用新版本，并可通过「更新」进入现有预览确认后升级。
- 修正 SSH Agent 新版本检测相关 Rust 测试导入的格式，恢复后端格式检查通过。

### cc-connect 本机 Codex 启动器 PATH 解析

- 本机解析 `codex` / `codex.exe` 时跳过 cc-connect 托管的 `remote-manager/bin`，避免 PATH 里的 wrapper 把自己当成真实启动器；Windows 仍按 `.exe/.cmd/.bat/.ps1` 在其余 PATH 项中查找。
- 修复真实 Codex `.cmd/.bat` 启动器位于含空格、中文或 `\\?\` 扩展前缀的 Windows 路径时，远程 app-server 探针被 CMD 截断路径并启动失败的问题；批处理改用安全 `call` 边界并保留参数、stdin/stdout 与退出码。非 UTF-8 的中文系统错误也会按本地编码正确显示，不再出现乱码。

### cc-connect 微信授权

- 修复 Telegram、飞书或企业微信存在“已启用但 allow_from 尚未填写”的设置草稿时，微信扫码授权在二维码生成前被全 Profile 校验阻止的问题；授权准备现在只隔离禁用无效的其他平台草稿，保留其输入和凭据，已完整配置的平台继续保持启用。微信旧 ID 无效时允许重新扫码，常规保存/连接仍严格拒绝任何启用但无明确用户 ID 的平台。

### 供应商与终端路径修复

- 修复供应商详情/编辑弹框内的删除确认框被父级弹框遮挡的问题；确认框与遮罩现在使用供应商域既有的较高层级，取消、确认和 Esc 语义保持不变。
- 修复终端输出中的 `/D:/...`、`D:/...` 文件路径传给 Windows Explorer 时被解释为默认目录的问题；打开边界现在规范化为原生 Windows 路径，普通文件继续在对应父目录中选中。

### 供应商导入

- 从 cc-switch 导入供应商时，“导入密钥”选项现在默认勾选；用户仍可在提交前取消，密钥继续仅写入后端 `providers.db`，不会在列表、预览或日志中返回明文。

- SSH 主机「CLI 集成」打开时自动检查 `cli-manager-ssh-agent` 的签名发布版本（优先安装包内置，不建立 SSH 连接）。若已记录或最近检测到的远端版本更旧，展示可用新版本，并可通过「更新」进入现有预览确认后升级。
- 解析本机 Codex 启动器时跳过 cc-connect 托管 wrapper 目录，避免 PATH 里的 wrapper 把自己当成真实 `codex`。
- 修正 SSH Agent 新版本检测相关 Rust 测试导入的格式，恢复后端格式检查通过。
- 将仅供 Unix 回归测试使用的 Codex 启动器解析辅助函数限定为 Unix 编译，Windows 
pm run tauri dev` 不再输出未使用函数告警。

### 项目配置

- 编辑终端的环境变量字段新增 JSON 格式悬浮示例；移除与悬浮卡片重复的浏览器原生提示，示例区支持一键复制；输入区改为默认 3 行、可纵向调整的等宽 JSON 文本域，并沿用项目维护弹框的主题样式与中英文文案。

### 首次升级启动

- 修复本地用量记录较多时，数据库迁移超过 15 秒就被误判为启动失败的问题；不可取消的迁移现在保持加载状态，并明确提示首次升级可能需要数分钟，避免重复重试导致迁移反复中断。
- 修复百万级历史用量数据库升级时 migration 32 在启动事务中执行全表项目路径回填、可能阻塞数十分钟的问题；兼容层保持原 migration checksum，并把历史回填改为数据库加载后的单飞小批次后台任务。主界面可先启动，回填可中断、可重启续跑，重名项目与 SSH 项目不会被错误映射。

### Shell 选择器图标

- CMD、Git Bash、Windows PowerShell、PowerShell 7 与 WSL 改为优先使用随应用打包的匹配图标，不再依赖运行时从可执行文件提取而出现通用图标或缺失；自定义 Shell 继续保留原生图标提取与通用兜底。

### 供应商目录

- 修复关闭供应商详情或编辑流程后目录仍残留上一项选中样式的问题；视觉选中态现在仅在对应详情打开期间显示，内部选择缓存和重新进入详情的上下文恢复保持不变。
- 修复关闭供应商详情后 Mantine 将焦点返回目录行、导致该行残留矩形焦点环的问题；焦点现在在退出动画完成后转移到现有的目录 surface 导航控件，不再触发供应商行或整页的额外轮廓，编辑表单仍会先返回详情弹窗。
- 设置 → 供应商设置中的目录、详情、密钥、导入、CLI Home、路由与编辑表单操作统一使用项目按钮样式；主、次、轻量、危险、成功和图标操作保持一致，原有加载、禁用、链接、键盘与无障碍行为不变。
- 调整供应商设置按钮为常规字重；详情页“删除”改为与“编辑”同层级的轻量危险按钮，避免裸文本风格与其他操作不一致。

### 历史用量与请求日志加载性能

- 请求日志打开、筛选、翻页和汇总改为直接读取已持久化的 SQLite 数据，不再在每次读取前等待递归扫描历史文件；应用启动、60 秒定时任务和手动刷新统一执行单飞增量同步，并仅在数据变化后失效相关查询。
- 请求日志同步会物化规范化项目路径，项目筛选直接使用 SQLite 中的 Windows、WSL、UNC 与 Worktree 路径候选，不再为筛选刷新历史索引；路由归因改为写入时按会话定向处理，旧记录由后台单次修复，不阻塞日志读取。
- 本地历史统计优先复用内存或持久化索引快照，默认包含 OpenCode 的统计也可按数据库与 WAL 指纹命中聚合缓存；普通页面读取不再触发递归历史目录扫描，显式同步与远程手动刷新语义保持不变。
- 新增 v32 兼容迁移，为可恢复的旧请求记录回填规范化项目路径并传播到同会话路由记录；剩余旧记录使用有界项目 key 兼容匹配，升级后无需等待源目录重扫即可继续按项目查看。
- 修复仅 Copilot、Pi、Cursor、Kiro、Cline 等非请求日志来源变化时历史统计缓存未失效的问题；请求日志缓存仍只在对应文件或行变化时刷新。
- 请求日志与统计看板的手动刷新会排队执行点击后的强制同步，不再复用点击前已开始的扫描；统计同步失败时保留旧数据和原刷新时间，并显示中英文错误。

### 路由故障转移与请求 usage

- 修复故障转移候选处于 circuit-open 或 Key cooldown 时被误计为真实 provider 失败、错误消耗重试预算并快速打开全部 circuit 的问题；候选跳过现在不累计熔断失败，队列后方仍可尝试的供应商会继续接收请求，所有候选不可用时仍保留 fail-fast `503 routing_provider_circuit_open`。
- 修复同一供应商多密钥或整流重试的真实上游请求未逐次消耗 attempt 预算的问题；现在每次 HTTP send 都使用唯一 attempt index，失败发送逐条落库，且不会超过配置的最大请求次数。
- 路由失败/候选跳过且没有 Token 的记录改为 
ot_applicable`，不再污染成功响应缺少 usage 的数据质量提示；成功响应确实缺少 usage 时仍显示 `missing`，请求日志同步提供中英文状态文案。
- 自动故障转移关闭时不再显示上一次运行留下的熔断/降级状态；每次开启或关闭自动故障转移都会重置当前 CLI 类型的 daemon 熔断状态，避免旧状态跨开关周期残留。

### 路由历史用量异常详情

- 历史用量分析的请求日志现在会透传路由失败的稳定错误码与安全异常摘要；失败/跳过记录不再只显示笼统的“usage 不适用”，而是优先展示脱敏后的上游报错，或回退到本地化的路由错误说明与 HTTP 状态。
- 新增 v33 可空诊断字段迁移及幂等 schema bootstrap：仅从允许的上游 JSON 错误字段提取文本，写入前遮蔽密钥、Bearer/JWT 等敏感值并限制长度；不会保存完整请求、响应或 headers，旧记录继续兼容。
- 请求日志错误状态新增“查看异常详情”弹窗，显示供应商、HTTP 状态、稳定错误码和可用的安全详情；支持中英文、长文本滚动与 Esc 关闭，点击入口不会触发行双击打开会话。

### 供应商快捷切换

- 修复终端右侧供应商面板拖拽排序时卡片横向偏移扩大滚动区域、触发底部横向滚动条的问题；拖拽现在仅沿纵轴移动，原有排序与纵向滚动保持不变。

### Agent MCP 与 Skills 会话诊断

- 修复 Codex `mcp list --json` 返回 `auth_status` 时未被能力诊断识别的问题；深度检查现在可正确呈现已认证与未认证 MCP 的正常/异常状态。详情行同时显示 MCP 是否已启用与独立的运行健康状态；无会话证据且 Codex 未提供健康信息的 stdio MCP 仍诚实显示为未知。

### 终端 OSC 52 剪贴板

- 内置终端现在拦截远程/全屏 TUI 发出的 OSC 52（含 tmux DCS passthrough），解码后写入 Tauri 本机剪贴板，不再依赖远端 `xclip`/`DISPLAY`。序列会从可见输出中剥离，避免刷出 base64。
- 仅实时 PTY 输出会写剪贴板；daemon replay、reset 和会话回放不会用历史 OSC 52 覆盖当前剪贴板。查询仅在用户显式开启默认关闭的读取权限后回应当前剪贴板内容，清空和非法 payload 不改剪贴板。（Refs #211）
- 「设置 -> 快捷键」提供独立的 OSC 52 写入与读取本机剪贴板开关；关闭后仍剥离序列，且对应操作不会发生。
- `Ctrl+Shift+C` 在终端中复制选区（可在「设置 -> 快捷键」改绑），并仅在终端区域阻止 Chromium 检查元素；调试仍用 F12。

### macOS Fcitx5 终端输入

- 修复 macOS 上 Fcitx5 确认中文候选后，xterm 的延迟 Process-key 回退可能将同一段 CJK 文本第二次通过 onData 写入 PTY 的问题。共享输入边界现保留既有 80 ms 跨来源去重，并只在 helper textarea 的近期 Process-key 检查点内去除同源精确重发；普通 Shell、Codex 与其他内置终端 CLI 共用该保护，新的 composition 开始会清除检查点，避免吞掉用户刻意连续输入的相同中文。

### Git 变更面板

- 修复 Windows 上 libgit2 误判仓库所有者导致 Git 变更列表显示“无文件变更”的问题；仅在所有者校验失败时受锁保护地兼容重试，并在确实失败时显示真实错误。

### Hook 审批通知

- 修复 Codex 子 Agent 的非交互工具 Hook 被直接当成父会话待审批、导致桌面宠物和通知渠道误报的问题；共享 Hook 入口现在暂存缺少显式审批证据的子 Agent `PermissionRequest`，通过 Hook 时记录的 rollout 字节基线、同一子 Agent 工具进展或会话结束确认任务已继续，无法确认时在 15 秒后保守提醒。主 Agent、携带明确说明的真实子 Agent 审批、后台 daemon、SSH 与远程托管通知保持原有即时/保守行为。
- 收紧共享审批仲裁边界：SSH spool 的 Codex 权限请求立即进入既有全局通知链路；本地/WSL 暂缓记录必须同 source、环境、tab、session 与子 Agent 才能被消解。转录路径复用允许根校验，越界路径不再被 daemon 轮询，WSL UNC 仅保留事件相关性和超时兜底。

### Trellis Codex 工作流

- Codex 的 Trellis 执行流默认改由主会话直接处理；只有用户明确要求子任务，或主会话提前询问并获得明确同意后，才会派发研究、实现或检查子任务。

## [V1.3.7] - 2026-08-19

### Kimi Code 历史会话与实时统计

- 本地与 WSL 的当前 Kimi Code 历史接入列表、搜索、统计、删除和恢复：读取 `$KIMI_CODE_HOME` 或 `~/.kimi-code` 下的 `session_index.jsonl` 与 `sessions/*/agents/main/wire.jsonl`。catalog 刷新会索引主会话 `wire.jsonl`（不含子 Agent）；catalog 未就绪时仍可按精确 sessionId 直查磁盘供实时统计。索引按 latest-wins 读取并忽略畸形普通记录，最终 tombstone 不会被残留目录重新“复活”；删除会备份后移除整个会话目录，并向 append-only 索引追加带换行边界的 deletion tombstone，不会整文件重写或覆盖并发追加。恢复使用 `kimi --session <id>`，会话 ID 在进入 shell 命令前执行白名单校验。旧 `~/.kimi` 不会被扫描或迁移；SSH Kimi 历史仍不支持。
- Kimi 历史解析对齐当前 wire protocol：从 `context.append_loop_event.event` 折叠助手内容、工具调用和工具结果，避免 `turn.prompt` 与 `context.append_message` 重复计入用户消息；Token 使用 `inputOther`、`output`、`inputCacheRead`、`inputCacheCreation` 映射，并对等值的 `step.end.usage` / `usage.record` 去重及相互回退，实时统计和历史看板不再漏计或重复计算 Token。
- 历史列表标题优先使用 `state.json` 的 `title`；仅在标题缺失且当前标题过弱时才回退 `lastPrompt`，避免把首条用户消息盖过 Kimi 会话名。
- 终端实时统计识别 Kimi 来源并严格绑定 Hook `sessionId`，不回退到项目最近会话。历史根优先使用历史来源设置，其次 Hook 配置目录，不会给本地启动注入 `KIMI_CODE_HOME`。

### OpenCode 会话兼容

- 修复 OpenCode Hook 将子 Agent 会话 ID 覆盖到主终端标签页的问题：Hook 现在按 OpenCode `sessionID` 识别根会话，跟踪父子关系并忽略子会话生命周期通知，顶部 Session ID、实时状态和后续恢复保持绑定到主会话。
- 历史会话“继续对话”新增 OpenCode 支持，使用真实 `session_id` 构造 `opencode --session <id>`；SQLite locator、无效 ID 和项目参数中的重复 `--session/-s`、`--continue/-c`、`--fork` 不会污染恢复命令。
- 历史会话删除新增 OpenCode SQLite 支持：仅接受默认 OpenCode 数据库中的合法 `ses_...` locator，在单个事务内依次删除关联 `part`、`message` 和会话记录；目标不存在、数据库异常或 schema 不兼容时不会留下部分删除，成功后才刷新历史索引缓存。
- OpenCode TUI 新增隔离的剪贴板快捷键适配：Windows 下选中文本后 `Ctrl+C` 复制、`Ctrl+V` 粘贴、`Ctrl+Shift+V` 多行粘贴可正常使用；无选择时 `Ctrl+C` 仍发送中断，Claude、Codex、Grok、CC/CX 和 Pi 继续使用原有通用终端输入路径。

### Kimi Code CLI 与 Hook 集成

- SSH 主机“CLI 集成”新增 Kimi Code，支持 `$HOME/.kimi-code` 默认根、项目级覆盖、非空有效覆盖根的 `KIMI_CODE_HOME` 安全注入，以及远端 Hook 的检查、事务预览、安装和卸载；空根保留远端原生环境，Kimi 仅作为 CLI/Hook source，远程历史继续只支持 Claude Code 与 Codex CLI。
- 设置“Hook”页新增当前 Kimi Code 的独立 bridge、目录、状态、六个模块和全量安装/删除；本地状态与安装直接使用结构化 TOML planner，不再启动 Kimi CLI 或 `doctor` 子进程，缺少 Kimi CLI 时仍可快速检查和安装 Hook；以精确 owner 管理九个 Hook definition，并继续保留用户/第三方条目与注释。SSH Agent 远端安装仍保留 current-product doctor candidate 校验。
- Kimi `PermissionResult` 与 `Interrupt` 补齐审批和取消状态闭环；Subagent 事件进入安全绑定、通知与 Replay，但不会创建缺少稳定 transcript identity 的子 Agent 分屏。
- SSH Agent 升级到 `0.1.9`、协议保持 `1.11`；Kimi Hook installation record 不生成 history candidate 或历史 metadata，旧 Agent 不支持 Kimi 时显式返回真实错误。
- 修复 Kimi Hook 前端生命周期测试仅匹配 LF 换行的问题：Windows CRLF checkout 现在与 Linux/macOS 使用同一份测试提取逻辑；SSH Agent 的 Kimi TOML 规划测试仅在其实际支持的 Unix 路径语义下执行，Windows 主机测试不再误把临时目录当作远端 Linux 配置根。（Refs #219）
- 清理 Kimi CLI 诊断命令构造中的冗余可变绑定，后端 `cargo check` 不再产生该新增警告。（Refs #219）

### 终端 OSC 52 剪贴板

- 内置终端现在拦截远程/全屏 TUI 发出的 OSC 52（含 tmux DCS passthrough），解码后写入 Tauri 本机剪贴板，不再依赖远端 `xclip`/`DISPLAY`。序列会从可见输出中剥离，避免刷出 base64。
- 仅实时 PTY 输出会写剪贴板；daemon replay、reset 和会话回放不会用历史 OSC 52 覆盖当前剪贴板。查询仅在用户显式开启默认关闭的读取权限后回应当前剪贴板内容，清空和非法 payload 不改剪贴板。（Refs #211）
- 「设置 -> 快捷键」提供独立的 OSC 52 写入与读取本机剪贴板开关；关闭后仍剥离序列，且对应操作不会发生。
- `Ctrl+Shift+C` 在终端中复制选区（可在「设置 -> 快捷键」改绑），并仅在终端区域阻止 Chromium 检查元素；调试仍用 F12。
- 恢复 V1.3.2 鼠标策略：普通拖动选择终端文本，按住 Alt 才把点击/拖动发给底层 TUI，避免 Grok 松手重绘清掉选区。

### Git 变更面板

- 修复 Windows 上 libgit2 误判仓库所有者导致 Git 变更列表显示“无文件变更”的问题；仅在所有者校验失败时受锁保护地兼容重试，并在确实失败时显示真实错误。

### Hook 审批通知

- 修复 Codex 子 Agent 的非交互工具 Hook 被直接当成父会话待审批、导致桌面宠物和通知渠道误报的问题；共享 Hook 入口现在暂存缺少显式审批证据的子 Agent `PermissionRequest`，通过 Hook 时记录的 rollout 字节基线、同一子 Agent 工具进展或会话结束确认任务已继续，无法确认时在 15 秒后保守提醒。主 Agent、携带明确说明的真实子 Agent 审批、后台 daemon、SSH 与远程托管通知保持原有即时/保守行为。
- 收紧共享审批仲裁边界：SSH spool 的 Codex 权限请求立即进入既有全局通知链路；本地/WSL 暂缓记录必须同 source、环境、tab、session 与子 Agent 才能被消解。转录路径复用允许根校验，越界路径不再被 daemon 轮询，WSL UNC 仅保留事件相关性和超时兜底。

### Trellis Codex 工作流

- Codex 的 Trellis 执行流默认改由主会话直接处理；只有用户明确要求子任务，或主会话提前询问并获得明确同意后，才会派发研究、实现或检查子任务。

### 供应商快捷切换

- 修复终端右侧供应商面板拖拽排序时卡片横向偏移扩大滚动区域、触发底部横向滚动条的问题；拖拽现在仅沿纵轴移动，原有排序与纵向滚动保持不变。
- 终端右侧供应商面板的切换确认改为紧跟所选供应商卡片的紧凑内嵌确认条，沿用终端配色并精简为切换目标、生效范围和确认/取消操作，不再显示脱离终端风格的通用大弹框与冗长配置路径。
- 精简供应商快捷面板的路由开关区域，移除“本地路由”和“自动故障转移”旁的辅助小字，保留开关悬浮说明与无障碍标签。
- 修复自动故障转移队列未包含原当前供应商时的状态提交：队列首个实际成功的供应商现在也会通过既有安全热切换流程成为当前供应商，使快捷面板与设置页高亮保持一致。
- 修复应用重启后仅保留本地路由开启配置、daemon listener 未恢复的问题；daemon 连接完成后会自动协调持久化路由意图，并恢复本地与 WSL 接管所需的 listener 地址和实际端口。

### 供应商生命周期与项目级配置

- 修复停用、删除供应商时误把外部导入追踪或旧版 CCS 覆盖当作项目引用的问题：现在只检查项目及活跃 Worktree 的有效 schema-v2 `provider_overrides`，未被使用的已导入供应商可以正常操作；真实引用仍会被阻止，并在删除时显示准确原因。
- 供应商三点菜单的删除、上移、下移失败会显示具体可处理原因（引用、列表变更或数据暂不可用），不再统一提示“请稍后重试”。
- 项目/Worktree 切换供应商重新只写入自身覆盖，不再改写全局 CLI Home：Claude 在启动时使用独立 settings 加 `--settings`，Codex 使用真实 Home 下的独立 profile 加 `--profile`，密钥继续仅注入新进程环境。
- Grok Build 项目/Worktree 切换入口现在直接提示暂不支持，不展示可切换供应商，也不会写入覆盖或改动全局配置。

### 终端 Tab 与 Markdown 预览

- 终端会话 Tab 与 Workspan Tab 支持鼠标中键关闭，沿用原有关闭确认和焦点处理，不影响拖拽、重命名或右键菜单。
- 已配置 CLI 工具的终端始终保留右上角 Markdown 预览入口；Pi 等已登记历史来源会使用自身来源加载已绑定会话，尚未绑定会话或无可用历史时明确显示不可用状态。

### 侧边栏项目树

- 修复项目行悬停时的布局抽搐：启动操作位现在始终保留宽度，仅通过既有透明度与可见性过渡显示，不再在 `display: none` 与 `flex` 间切换并挤压项目标题或徽标。

### Pi Hook 与 Agent 能力

- 修复 Pi Agent 启动消息时被 CLI-Manager Hook 上报阻塞的问题：生命周期通知改为非阻塞发送，并为本地 bridge 请求加入 1 秒超时；SessionStart、运行中和停止状态映射保持不变。
- Agent 能力卡片现在识别 Pi MCP Adapter 的共享全局、Pi 全局及项目级配置，显示已激活和禁用的 MCP；静态配置仍按“健康状态未知”处理，但不再错误显示 `pi_mcp_extension_observability_unknown`。本机、WSL 与 SSH Agent 均复用同一发现语义，且不会启动 MCP Server 或暴露配置敏感内容。

### 远程托管

- 修复项目 Provider 锁定逻辑把运行时专用的 `--profile` 传给 Codex app-server、导致 cc-connect 启动探针立即失败的问题；app-server 继续使用完整 `-c` 覆盖锁定登记 Provider，普通 Codex 运行命令仍保留生成的 Provider profile。
- 修复 Provider 密钥只注入 cc-connect 父进程、未传入 Codex Agent 子进程的问题；受管配置仅保存环境变量占位符，不落盘密钥明文。

### 文件面板路径复制与跨项目拖拽

- 处理文件面板路径复制与跨项目终端拖拽需求：支持复制文件/目录的相对路径和绝对路径；从一个项目的文件面板拖拽到另一个项目的终端时使用绝对路径。（Refs #202）
- 跨项目拖拽到终端后保留原文件面板项目与目录位置，并在终端插入路径后自动追加一个空格。（Refs #202）

### 终端 Tab 图标

- 修复 OpenCode 和 Pi 终端 Tab 图标使用全局文本色导致在终端主题下对比度不足的问题，改为继承当前 Tab 前景色。

### 历史会话索引

- 优化历史会话 catalog：FTS5 trigram 索引改用紧凑 detail 模式，旧数据库首次打开时自动校验真实 FTS schema、重建索引并回收碎片；即使历史版本号已更新但 FTS 定义未完成迁移，也会自动修复；保留中英文三字符全文搜索和增量索引能力，不修改原始历史文件。

## [V1.3.6]

### 历史会话回看

- 新增历史会话两阶段智能命名：先以首条真实用户输入生成稳定来源标题，再按需或自动调用已配置的 Native Provider 生成本地标题；手动别名优先级最高，生成标题只写入 CLI-Manager 本地数据库，不修改 Claude/Codex/Grok Build 原始历史文件。（Refs #184）
- 智能命名默认关闭，支持历史会话工具栏与“设置 -> 历史会话”统一开关、Provider/模型选择、单会话手动生成/重试/清除；自动命名仅处理开启后的新会话，SSH 仅在在线可信 detail 下生成，离线/摘要缓存与无真实用户输入的会话不发起请求，失败静默记录且不会自动重试。（Refs #184）
- 历史会话详情新增默认“对话”页签，只突出用户与助手正文，并将工具调用、工具返回、思考过程、系统上下文及来源元数据按相邻区段折叠；搜索或从过程、变更、工具等视图跳转时会自动展开并定位。现有“原文”页签及完整消息、长文折叠和编辑能力保持不变。（Refs #184）
- 修复“对话”页签折叠详情展开后的虚拟列表高度测量，统一用户/助手气泡布局，避免内容重叠或出现大片空白。（Refs #184）
- “对话”页签进一步过滤系统/开发者注入、工具、思考和元数据，只显示用户实际输入与模型正文；完整信息继续保留在“原文”页签。（Refs #184）
- 补充识别 Claude 技能注入中的 `Base directory for this skill:` 内容，并同步覆盖本地、SSH 与旧快照解析，避免技能说明混入对话正文。（Refs #184）
- 历史会话列表改为整行单击打开详情，树展开、删除等独立操作不会误触打开；快速切换仍由现有最新请求优先机制保证只显示最后选择的会话。（Refs #184）
- 本地、WSL 与 SSH 历史消息增加向后兼容的结构化内容分段；旧收藏快照和暂未分类的来源继续按消息角色保守显示，不会出现空白。（Refs #184）

### 终端兼容性

- 补回 xterm 6.1 Beta 缺失的字符测量元素隐藏样式，修复 macOS 12 等不支持完整 `OffscreenCanvas` 字体指标的 WebView 在终端上方显示 32 个连续 `W` 的问题；保持现有 xterm 及 addon 版本不变。（Refs #208）

### 终端与文件字号

- 终端、文本文件预览和终端 CLI Markdown 预览新增紧凑字号提示：在 `Ctrl + 滚轮` 缩放后显示当前字号以及缩小、放大、恢复操作，最后一次操作 2 秒后自动隐藏；终端字号继续复用既有持久化设置，文件与 Markdown 预览保留临时字号。文件与终端 Markdown 预览同步采用“设置 -> 通用”的字体与字号，终端相关提示继承当前终端主题色。

### 文件预览

- 文件源码预览的 Monaco 内置 Unicode 歧义字符提示现跟随应用界面语言加载中文或英文资源，保留原有字符风险高亮与提示行为。

### Git Diff 审阅

- 修复多个变更文件首次打开 Diff 时总是显示第一个文件的问题；现在首次打开会直接显示用户点击的文件，后续文件导航和刷新后的目标回退保持不变。
- 修复打开 Git Diff 后点击文件级回退时确认框被 Diff 弹窗遮挡、界面失去响应的问题。
- Git Diff 的变更块回滚现在也会先进行二次确认，避免误操作。

### 侧边栏项目树

- 修复侧边栏折叠后运行中项目只显示状态圆点的问题；现在始终使用与新建项目和展开项目树一致的 CLI 工具图标。
- 折叠项目树的单击/双击行为与展开状态统一：单击跳转已有终端 Tab，双击启动新终端；同时提高项目分组浮层背景不透明度，避免内容穿透。
- 修复项目和 Worktree 右键“新建终端”误带入项目 CLI 或启动命令的问题；现在只在对应目录打开普通 Shell。

### SSH MFA 认证

- 修复 Windows 内置 ConPTY 终端中，输入 SSH MFA/OTP 验证码后连接立即关闭的问题；AskPass 现在复用所属 SSH 进程继承的标准输入/错误输出，避免重新打开 `CONIN$`/`CONOUT$` 导致验证码未正确交给 OpenSSH。新增不含密码、Token、验证码和 prompt 内容的 `ssh-askpass.log` 诊断日志，便于继续分析认证失败。（Refs #195）

## [V1.3.5]

### SSH MFA 认证

- 修复保存用户名/密码连接启用 Keyboard-interactive/MFA 的 SSH 主机时，AskPass 对 MFA 提示持续失败并循环输出、终端无法输入的问题；保存密码仍只自动填写普通密码提示，MFA/OTP/PIN 等后续挑战改为在所属交互终端隐藏输入。同步加固后台非交互策略、AskPass 内部环境优先级、broker token 长度和服务端 prompt 控制序列过滤。（Refs #195）

### Windows 兼容修复

- 设置 -> 开发者 -> Windows 兼容修复的说明补充 Codex CLI 在内部终端运行期间光标乱闪的修复；缺少该配置的新安装默认开启，已有明确关闭配置继续保留。

### Codex 终端光标

- 开发者设置新增默认关闭的“隐藏CODEX运行时光标”开关；开启后复用旧版 80ms 光标显示合并逻辑，仅作用于 Codex 会话，减少 MCP 加载和模型输出期间的光标闪烁；补齐首帧 Codex 识别，并在终端重新获得焦点后持续应用隐藏状态。

### 终端输出调度

- 修复多个终端持续输出时各自调度 xterm 写入导致同一浏览器帧集中占用主线程的问题；daemon live 输出改为 64 KiB 有界聚合，前端按可见优先且隐藏不饥饿的全局队列每帧只启动一个写入批次，并保持 Replay、Reset 与 write callback 后 ACK 时序不变。
- 修复普通终端运行 `tail -f` 等持续前台命令时右键“清屏”无效的问题；清屏现在先通过 xterm 解析路径清除当前视口，再保留 Ctrl+L 供 Shell/TUI 重绘，不中断前台进程且继续保留 scrollback。

### 终端会话恢复

- 修复普通 Shell 会话恢复旧画面时，终端尺寸与快照光标坐标不同步，导致后续 PowerShell、CMD、Git Bash 或 WSL 输出覆盖已有文字的问题。

### 实时统计

- 修复切换到不同项目的终端 Tab 后，“今日项目用量”仍显示上一个项目统计的问题；统计结果现在严格绑定当前项目作用域，同项目及其 Worktree 仍共享项目级汇总。
- 修复切换终端项目时今日项目用量因后台统计重算较慢而短暂显示空白的问题；按项目、来源及 Worktree 路径缓存已完成结果，切回项目先显示对应缓存并后台刷新，失败时保留该项目的最近有效数据。
- 修复侧边栏实时统计的会话时长持续显示为无效短时长的问题；历史解析现在优先使用 transcript 首尾事件时间，Codex 日志文件创建时间与修改时间相同时仍可显示真实会话时长，并保留无时间戳文件的文件时间兜底。
- Token 用量卡片的缓存命中项新增命中率小字，按输入、缓存读取与缓存写入的上下文 Token 计算；实时统计、文件、Git 变更、时间轴和系统资源面板统一标题栏尺寸、图标与背景，并与合并面板 Tab 栏保持协调。

### 供应商路由与故障转移

- 修复统一用量边界问题：兼容 CRLF SSE 分隔符，路由记录写入后立即使历史统计缓存失效，保留被路由替换会话的趋势/热力图/项目维度，分别记录失败供应商尝试，并在客户端取消或流中断时保存 partial/error 用量状态。
- 路由请求新增真实上游 usage 采集与统一用量记录：非流式响应和 Claude/Codex/Grok 流式响应按供应商返回 Token 记录实际出站模型、Provider、重试/降级和 usage 状态；历史请求日志与今日项目用量优先使用路由数据，缺失时回退本地会话日志并暴露数据质量字段。费用按当前模型费用配置实时计算，未知模型计入未定价 Token。
- 修复历史用量分析的请求日志状态列把路由记录显示为“本地会话”的问题，并精简为“路由 / 本地会话”；同时修复路由记录归属 SQL 失败被静默忽略、未回填历史文件路径的问题，使可匹配的项目和会话正常显示并可打开。
- 修复开启路由后同一 Codex 请求同时显示“路由”和“本地会话”的重复统计：统一按路由完成时间、会话/模型/输出及缓存归一化输入匹配，以路由真实响应用量替代本地回退；请求日志五张统计卡片在窗口缩小时保持同一行并自适应收缩。
- 优化请求日志分页查询：合并总数与模型汇总扫描，为路由去重匹配增加复合表达式索引并改用可索引的时间范围条件，减少大历史库首次加载和翻页等待。
- 新增终端右侧供应商快捷面板，支持全局切换、当前路由状态查看、自动故障转移队列管理和手动热切换；同时保留设置页的全局供应商预览、确认和应用流程，目标始终为当前 CLI Home，不清理项目/Worktree 级覆盖。
- 统一路由、侧边栏和设置页的队列顺序与状态展示：支持“已入队/正在使用”、上下移、拖拽和键盘排序；自动故障转移开启时按 `provider.sort_index` 连续显示 `#1/#2/...`，关闭时隐藏优先级标识并改为单选。
- 修复供应商侧边栏自动故障转移下重复显示上下移动图标的问题；关闭或重新开启故障转移时保留已保存的队列成员与 `sort_index` 顺序，避免供应商排序被重置。
- 本地路由开关负责 daemon 启停与当前 CLI Home 接管，关闭本地路由会先关闭自动故障转移；daemon 停止期间不再误显示为启用或允许接管。队列写入成功后同步 Hook 快照，新入口回放最近状态，再由后端轮询校准。
- 路由按 Claude/Codex/Grok 显示接管开关，高级信息折叠展示并支持自定义监听端口；队列隐藏 UUID 和冗余密钥，健康、降级、半开和熔断状态直接显示。daemon 日志记录候选顺序、熔断跳过、实际尝试、上游状态、流完成/断流和最终渠道。
- WSL 供应商切换与路由接管复用短生命周期配置计划，合并同一 Home 的读取、权限检查、暂存写入、验证和路由网关查询，缓存短时成功 endpoint 探测，并保留冲突保护与失败回滚；代理测试总耗时限制为 5 秒。
- 项目级 Codex 供应商优先使用真实 Home 下的 `--profile`，Claude 使用 `--settings`；Codex Responses 只有收到 `response.completed` 才计为成功，异常断流会熔断当前供应商并切换到下一渠道。重置故障转移状态后，活动渠道恢复为队列中第一个可用供应商。

### 供应商目录与配置

- 供应商目录改为全宽单行卡片，详情集中到“基本信息 / 生效配置 / API 密钥 / 完整配置”弹窗；通用配置使用可折叠 Monaco 编辑器，Claude 使用 JSON，Codex/Grok 使用 TOML。新建后可直接进入详情配置密钥，关闭未保存的完整配置前会确认。
- 供应商页面记住应用类型、目录/Home/路由页签、详情页签、选中项和滚动位置；Claude/Codex/Grok 使用对应 CLI 图标，界面文案统一去掉“原生”前缀，英文同步使用 `Providers`。
- 密钥状态改为“候选/已封存”和“当前密钥·生效中”；激活密钥会静默写入全局配置。模型映射支持远端模型和完整 URL，Codex/Grok 保留兼容字段但不再展示无效开关。
- Claude 模型映射支持角色名、自定义显示名称、回退模型和 `[1m]` 变体；切换 Claude/Codex/Grok 标签时默认选中当前全局供应商，没有当前项时选中列表第一项，并保留同一标签内的手动选择。
- 修复全局供应商被项目错误隔离、Grok/Codex 错误替换 Home、Claude 快照丢失通用配置、Codex 全局写入残留字段等问题；全局配置直接使用真实 Home，项目/Worktree 覆盖行为保持不变。
- 修复通用配置折叠/展开触发 Monaco `InstantiationService has been disposed`，应用后刷新目录状态，并在 Apply 前自动执行新鲜预检，确认页显示对应配置根目录。
- 设置页内嵌弹框按 Esc 只关闭自身，IME 组合态下的 Esc 不再关闭设置页；供应商启停开关补充被项目/Worktree 引用时的限制提示。

### CLI Home、WSL 与环境诊断

- 新增共享 CLI Home 解析，支持本机/WSL 自动与手动 Home、按环境持久化、发行版选择、派生 Claude/Codex/Grok 目标和显式根目录优先级；Grok 历史固定解析到 `.grok/sessions`。
- 修复 WSL Home 身份、路径、冷启动和本机/WSL 缓存混用问题；自动识别默认发行版真实用户 Home、规范化 UNC 路径，目录选择在自动和手动模式均可用。侧边栏供应商面板首屏只读取活动 Home、目录和路由快照，WSL 全局配置校验延迟到实际切换。
- 优化 CLI Home 首屏和保存流程：优先展示缓存，发行版扫描、Home 校验、供应商刷新和完整诊断改为非阻塞或按需执行；WSL 目录及读写权限检查合并为一次调用。
- 环境诊断按 Home/供应商/CLI 状态、配置目标、Hook/历史根目录和环境变量冲突分组展示，支持脱敏复制诊断信息和打开目标；派生路径卡片同时展示 Agent 与资源类型图标。

### Hook、Agent 与历史

- Hook 卸载现在同步清理 CC Switch 通用配置，保留用户和第三方配置，兼容自定义 `ccSwitchDbPath`、默认路径和 WSL 安全事务；CC Switch 不可用时不阻断本地 Hook 操作。
- 新增会话级 Agent 能力卡片，绑定当前 Tab 的 Session ID，展示 Claude、Codex、Pi、Grok Build、OpenCode 在本机、WSL 和 SSH 中的 MCP/Skills 状态；详情支持筛选、刷新和只读深度检查，配置与错误均脱敏。新增 OpenCode 托管会话插件入口，旧 SSH Agent 明确提示升级。
- Codex rollout sub-agent 从 `session_meta` 读取父会话关系并挂到主会话下，同时保留 Claude sub-agent 路径兼容；Toml 解析也修复了完整 Codex 文档被误当作单值、重复显示 `config_parse_error` 的问题。

### 终端、历史、统计与文件面板

- 修复新建普通 Shell 终端初始化时误执行快照恢复光标定位，避免初始提示符被推到终端底部；保留已有历史快照恢复后的光标重锚定。
- 修复终端恢复历史画面后尺寸重排导致 PTY 从过期光标位置写入、覆盖已恢复内容的问题；恢复时重新同步终端尺寸与快照光标坐标，兼容 PowerShell、CMD、Git Bash 和 WSL。
- 修复多个终端持续输出时各自调度 xterm 写入集中占用浏览器帧主线程的问题：daemon live 输出改为 64 KiB 有界聚合，前端按可见优先且隐藏不饥饿的全局队列每帧只启动一个写入批次，并保持 Replay、Reset 与 write callback 后 ACK 时序。
- 开发者设置新增默认关闭的“隐藏 CODEX 运行时光标”开关，仅作用于 Codex 会话；补齐首帧识别，并在终端重新获得焦点后持续应用隐藏状态。Windows 兼容修复说明同步补充该能力。
- 实时统计严格绑定当前 Tab 的项目作用域，同项目及其 Worktree 共享项目汇总；Token 卡片新增缓存命中率，实时统计、文件、Git 变更、时间轴和系统资源面板统一标题栏、图标与背景。
- 文件面板和 Git 变更面板统一支持复制本地/SSH 绝对路径、AI 路径和项目相对路径，覆盖文件树、搜索结果、根区域及 Git 文件/目录节点；“复制路径为”菜单原位切换，二级菜单通过 Portal 渲染，窄侧栏不再裁剪，并同步完善中英文文案和语义图标。
- 侧边栏项目树移除图标外围的圆形背景，历史树、统计树和项目选择器保持原有样式。

### SSH 与兼容性修复

- 修复保存用户名/密码连接启用 Keyboard-interactive/MFA 的 SSH 主机时 AskPass 循环失败、终端无法输入的问题：普通密码提示仍自动填写，MFA/OTP/PIN 等挑战改在所属交互终端隐藏输入；同时加固后台非交互策略、AskPass 环境优先级、broker token 长度和服务端 prompt 控制序列过滤。（Refs #195）

## [V1.3.5] - 2026-08-06

### Windows 便携版与数据目录

- 新增 Windows x64 便携 ZIP；便携版通过程序旁的 `portable.flag` 识别，默认把 CLI-Manager 自身数据保存在程序目录的 `data` 子目录，解压即可运行和整体迁移。
- 设置 -> 通用底部新增“数据存储”，安装版与便携版都可选择自定义数据根目录或恢复当前分发的默认目录；用户可选择迁移全部现有数据并重启，或不迁移直接重启使用目标目录。自动迁移只允许空目录，不合并、不覆盖，且运行中的终端或后台任务会阻止切换。
- 数据根目录统一覆盖数据库及 WAL/SHM、Store、日志、缓存、附件、备份、Provider 和桌宠等原 `%USERPROFILE%\\.cli-manager` 内容；`.claude`、`.codex`、WSL、SSH 与项目目录不受影响。便携版保留更新检查，但只打开 Release 下载新版 ZIP，不调用安装器。（Refs #199）
- 修复 Windows 启动时规范化路径的 `\\?\\` 前缀被 SQLite URL 当作查询参数解析，导致数据库初始化失败的问题。

### 设置页面响应式布局

- 修复远程连接设置页面在宽屏下固定最大宽度导致右侧大面积空白的问题；页面内容现在会随可用宽度伸缩，并在窄分辨率下让标题、状态徽标和操作按钮自动换行。

### Tab 图标在 CLI 工具变更后不刷新

- 修复项目的 `cli_tool` 从一种 CLI 切换为另一种（例如 codex 改为 opencode）后，已启动会话的 Tab 厂商图标仍停留在原始工具的问题。Tab 图标现在优先按照项目当前配置的 CLI 工具解析，不再仅依赖会话启动时的命令行推断。

### Tab CLI 工具图标补齐与新增 Kimi

- 修复 OpenCode、Pi、Amp、Aider、Crush、Cline、Goose 等没有厂商归属的 CLI 工具在 Tab 上不显示图标的问题；Tab 图标回退链调整为厂商图标 -> CLI 工具图标 -> 无图标，普通 Tab、Workspan Tab 与拖拽预览使用同一套回退。
- 新增 Kimi CLI 工具支持：命令为 `kimi`，使用 LobeHub Kimi 彩色图标，`vendor` 为 `kimi`（沿用现有厂商图标）；暂不接入历史记录解析。

## [V1.3.4] - 2026-08-05

### WSL 文件浏览器稳定性

- 修复 WSL 项目打开文件浏览器后快速切换标签可能卡死的问题：Git 状态与路径解析子进程增加 30 秒超时，非 Git 目录停止周期性重复探测，且旧项目查询结果不再覆盖当前项目；手动刷新可重新检测仓库状态。

### 文件浏览器项目切换

- 修复切换终端项目时文件编辑器自动关闭全部预览的问题；现在按本地/WSL/Worktree 实际目录或 SSH 主机与远端根目录分别保留已打开文件、活动文件和未保存内容，切回项目后原样恢复，关闭对应文件编辑器 Tab 后清理；同时仅允许当前可见 Workspan 的活动编辑器同步项目，避免隐藏编辑器形成状态反馈循环导致 Tab 切换卡死。

### 本地 Token 用量与请求记录

- 历史用量分析新增 CC Switch 风格的本地请求级统计，覆盖 Claude、Codex、Gemini、OpenCode、Grok，展示请求数、输入/输出/缓存 Token、真实总 Token、缓存命中率、趋势、来源/模型构成及本地费用估算。
- 请求记录复用现有 `request_logs` 增量同步与去重机制，Gemini 按消息、Grok 按完成回合、OpenCode 按 SQLite 会话消息写入稳定事件；记录页支持五类来源、项目、模型和日期筛选。
- 保留现有会话统计、项目排行、热力图、效率分析及独立 ccusage 看板；未知模型费用归入未定价 Token，不使用来源显式成本覆盖本地定价。

### 实时统计刷新

- 修复实时轮询命中旧历史索引详情的问题：检测到会话文件变化后直接读取最新详情，手动刷新也会执行一次强制读取。

### 终端 Markdown 预览

- 修复 Hook 完成时新会话尚未进入历史索引导致预览为空的问题：绑定当前 `cliSessionId` 的预览会等待一次索引刷新，首次失败也不会锁死后续打开/刷新；终端背景图、透明层与原有 xterm 内容渲染保持不变。
- 修复启用终端背景图时 Markdown 预览按钮被内容层遮挡、无法点击的问题；预览面板现在通过同一背景图层显示终端背景，并保留无背景时的不透明主题面板。
- Markdown 共享渲染器新增行内与块级数学公式，使用 KaTeX 渲染并支持长公式横向滚动；代码块、原始 HTML 安全策略和既有 GFM 行为保持不变。
- 修复预览将完整的 `markdown` 代码围栏误当作普通代码展示的问题；顶层 Markdown 源码围栏会在终端预览中解包，保留内部真正代码块的原样显示。
- 终端 Markdown 预览新增历史回答选择器，可在当前会话内切换查看所有非空 assistant 回答，不再固定只能查看当前轮次。
- 终端 Markdown 预览回答选择器改用可滚动的主题化列表，滚动条沿用终端配色；预览内容支持 `Ctrl/⌘ + 滚轮`调整字体大小，KaTeX 恢复设计字号以提升公式清晰度。
- 恢复的 Claude/Codex 终端只要已绑定 `cliSessionId` 即可直接打开 Markdown 历史预览，不再要求本轮 Hook 先完成。

## [V1.3.3] - 2026-08-03

### 新增
- **Web 主机删除**：设备卡片悬浮时显示删除图标，确认后解除当前账户与该桌面主机的配对。
- **Web 首页设备管理**：桌面主机首页新增名称/主机名/平台搜索和在线状态筛选；主机信息使用每行多张的自适应卡片网格展示，设备区域固定为 720px 高度并在卡片超出时内部滚动。卡片聚焦主机、系统、桌面端版本与最后心跳，不展示 CPU、内存、架构和分辨率，并保留配对、实时状态与进入工作台的现有行为。
- **Web 软件实例身份**：安装版与 Dev 版分别持久化独立软件 ID，并共享同一机器 ID；两者可同时连接 Web 服务、独立配对和上传项目快照，不再因共用设备 ID 相互覆盖。
- **Web 项目树右键菜单与快捷启动**：项目、分组和 Worktree 支持对齐桌面端的右键菜单；在线设备可通过悬浮 Play 按钮快速启动项目、Worktree 或分组，并通过桌面 operation 执行外部终端、分屏、目录/文件、历史、编辑、重命名、Provider、批量 Shell 和 Worktree 操作。危险操作继续经过服务端确认标记和桌面原生确认，Web 不传递路径、环境变量或 Provider 敏感配置。

### 设计
- **Web 视觉规范**：Web 端主视觉统一定位为 macOS 磨砂玻璃简白风，明确磨砂材质仅用于导航、工具栏、抽屉、弹窗和浮动控件，主要内容保持高可读的近不透明表面。

### 调整
- **Web 项目树字号**：项目名称字号调整为 13px，并降低字重、收紧项目行内间距，侧边栏项目列表更紧凑。
- **Web 项目树层级信息**：收紧二级目录缩进，移除项目行右侧状态小圆点及项目名称下方的 Codex/Claude 来源文字。

### 修复
- **Tauri 开发启动恢复**：Windows 下检测到本地开发版 `cli-manager.exe` 被旧进程占用时，自动结束匹配的开发进程并重试启动一次；不影响安装目录中的生产版程序。
- **远程连接概览**：远程连接入口卡片改为跟随设置内容区宽度伸缩，并在未打开详情抽屉时主动加载 Web 设备配置与运行状态。
- **Web 主机壁纸显示**：修复桌面端上传的系统壁纸已到达 Web 端但被主机卡片背景层遮挡的问题。
- **Web 项目树同步与拖拽**：Web 左侧项目树复用桌面端的分组、项目、Worktree 结构、CLI/Worktree 图标和选中样式，不再上报或展示历史会话列表；在线桌面支持同层排序和跨分组拖拽，结果回写桌面端并以桌面快照为准。
### 新增

- **终端内 Markdown 预览**：Claude/Codex 回合结束后，终端右上角可打开同一终端内的分屏预览；预览复用历史会话原文解析，支持本地、WSL、Worktree 与 SSH，并跟随当前终端主题渲染。
- **SSH 终端任意文件粘贴**：SSH Agent `0.1.7` / protocol `1.10` 新增 `fileAttachAny` 能力；Ctrl+V、右键粘贴和原生拖拽可上传任意类型的非空普通文件，单文件固定上限 20 MiB，并在私有远端缓存中保留安全原文件名。目录、符号链接和路径穿越继续拒绝；Agent `0.1.6` 仍可上传原有 5 MiB 图片，粘贴其他文件时明确提示升级。
- **项目外部终端入口**：普通项目右键菜单在内置终端模式下新增“打开外部终端”，复用项目路径、Shell 与 CLI 启动命令；精简模式或全局外部终端模式继续使用原有入口，不重复显示同义操作。
- **Windows Hook 任务栏提醒**：CLI-Manager 失焦时可按现有 Hook 事件筛选独立触发任务栏闪烁，默认闪烁 5 次，也可持续到窗口重新聚焦；系统 Toast 与任务栏提醒分别启停，未绑定终端 Tab 的外部 Hook 同样可提醒。（Refs #176）
- **终端状态标记**：仅在当前可见布局确实包含多个 Pane 时显示，单 Pane 即使有多个 Tab 也不画线。当前焦点 Pane 默认使用 `#51A0CC` 边框色；主会话 Hook 的完成、错误与审批状态使用可配置颜色，并在窗口失焦、最小化或进入托盘后仅保留后台状态线。标记严格以终端内容区为边界，不包围 Pane Tab 栏；终端设置提供完整边框、顶部标记两种样式及颜色选择器，旧 `tab-frame` 配置自动迁移为顶部标记，配置默认启用、持久化并参与偏好同步。
- **SSH 终端图片粘贴**：SSH Agent `0.1.6` / protocol `1.9` 新增分块图片附件协议；Ctrl+V、右键粘贴、PixPin 等截图临时文件和原生拖拽会先上传到远端用户的 XDG 缓存，再向终端粘贴远程路径。图片不会写入项目目录，并具备格式、5 MiB、1200 万像素、SHA-256、权限和 48 小时清理限制；旧 Agent 会提示升级且不会回退粘贴本机路径。
- **资源持续上涨诊断**：调试模式开启后每 30 秒将应用主进程、WebView、PTY daemon、终端子进程及前端运行时快照写入独立的 `resource-diagnostics.log`；输出队列达到 4 MiB 或 1024 帧时记录去重告警与恢复状态，沿用单文件 10 MiB、保留 7 天的轮转策略，且不记录终端正文、命令或环境变量。

### 调整

- **终端滚动条**：滚动滑块默认以更窄的视觉宽度融入终端，悬浮后恢复完整宽度，兼顾简洁显示与拖拽操作。
- **命令模板配色层级**：移除筛选项、模板图标、命令预览、列表悬浮态及操作按钮的蓝色强调，统一为适配黑色背景的黑白灰层级。
- **终端状态标记开关**：终端设置新增状态标记启用开关并默认关闭；旧配置缺少开关字段时同样按关闭处理。关闭后保留已选样式与颜色，仅停止渲染焦点及 Hook 状态线。默认焦点色改为跟随终端弱化色与背景色，顶部标记的左右竖线缩短至内容高度的 2%；样式选择改用真实双 Pane 终端 Demo，并直接复用实际标记结构；选中态改用浅色背景、绿色标签与勾选，不再叠加绿色卡片边框。Demo 内容区改为自适应剩余高度，完整边框底线不再被裁剪，并为顶部标记提供清晰可见的短竖线。完成、错误和审批颜色改为可选预览状态，点击选项或颜色控件后，两种 Demo 会同步使用对应颜色。
- **文件浏览器悬浮提示**：取消文件树、文件搜索结果、代码搜索结果及顶部项目区域的路径悬浮提示；搜索、刷新、关闭等操作按钮提示保持不变。
- **R2 发布域名动态注入**：GitHub Actions 的 `R2_PUBLIC_BASE_URL` 现在是桌面更新器、SSH Agent 清单、安装命令及发布脚本的唯一构建配置源；发布前统一校验 HTTPS Origin，并继续保留 GitHub Release 备用源与静态更新签名公钥，后续更换 R2 自定义域名无需全仓库替换。
- **终端粘贴图片目录**：通过 `Ctrl+V`、右键菜单或粘贴事件写入的剪贴板图片统一保存到用户数据目录 `.cli-manager/attachments`，不再在各项目目录生成附件目录；原有文件名去重、5 MiB 限制和 2 天自动清理保持不变。

### 已知问题

- **Pi Coding Agent 连续输入法漂移（未解决）**：Windows Pi 首次 composition 正常，但候选上屏后的第二次输入仍可能把拼音画到终端最右侧且只显示一个字符。本轮已加入 Process key 同步重钉、Pi 编辑区域软件光标优先、composition 期间 Pi render/cursor 动态刷新及相应合成回归；自动测试通过，但人工验收仍失败，当前实现仅作为后续诊断基础，不视为修复完成。（Refs #177）

### 修复

- **子任务分屏操作与滚动条**：子任务 transcript 分屏仅保留关闭操作，隐藏不适用的独立 Tab 还原和终端全屏按钮；改用覆盖式滚动条复用终端的窄条、颜色与悬浮放大交互，拖拽时同步原生内容滚动且不改变 Pane 布局。
- **Claude 子任务转录渐进加载**：子 Agent 路径优先从父会话 transcript 的真实位置推导，不再受 Worktree 工作目录干扰；`AgentToolStop` 仅用于发现和更新内容源，不再提前结束仍在运行的子任务，避免输出到任务末尾才一次性回填。
- **命令模板加载占位**：加载骨架改为跟随终端弹层的深色表面，避免在黑色终端中出现突兀的浅色占位块。
- **SSH 通用文件能力错误依赖 CLI 配置**：SSH 项目即使未配置 Claude/Codex 等 `cli_tool`，也可通过已安装的 SSH Agent 浏览远端文件、粘贴或拖放图片；仅远端历史功能继续要求明确的 CLI 来源。
- **终端光标显隐**：移除通用 DECTCEM 延迟拦截与 Codex 专用光标处理，所有 CLI 的光标显隐和位置恢复原生终端行为；透明背景归一化保留 Claude 的单格反色软件光标。
- **Hook 配置目录失效处理**：Claude、Codex、Pi、Grok 桥接的已选配置目录被删除或暂时不可访问时，状态刷新及其他工具的 Hook 操作不再被目录不存在错误阻断；明确安装或卸载目标工具时仍保持目录校验。
- **Grok TUI 鼠标交互**：全屏 Grok 等启用终端鼠标协议的 TUI 现在可直接接收普通点击与拖动，自绘滚动条不再要求按住 Alt；文本选择遵循标准终端行为，鼠标策略已从 `XTermTerminal` 按职责拆分。
- **Hook 安装状态检测入口**：Claude、Codex、Pi、Grok 桥接关闭后仍显示真实安装状态徽标，并可通过页面顶部统一刷新；桥接关闭继续隐藏模块、路径与安装操作，刷新不会自动启用或重装 Hook。（Refs #176）
- **Pi Coding Agent 用户消息渲染**：修复 OSC 133 扫描器遗漏相邻集成序列之间普通文本的问题，Pi 提交后的用户消息、前景色与 ANSI 控制序列不再被前端归一化吞掉；Pi 识别与诊断职责保持独立，撤销无效的 `DEC 2026` 过滤和 viewport 刷新方案。（Refs #177）
- **Pi Coding Agent 输入法、工具状态与历史恢复**：中文输入法的原生候选框改为锚定限定范围内最后一条 Pi composer 底边，组合文字仍保留在真实输入行；新 PTY 缺省声明 truecolor，Windows 不修改 `TERM`，WSL 自动转发 `COLORTERM`。普通工具调用背景在写入 xterm 前由可跨 frame 的 CSI 转换器精确清除，不再依赖私有缓冲区 API，并保留工具前景语义色、用户/自定义背景、真实 Diff 和其他 ANSI/OSC。Pi 本地历史会话支持 `pi --session <session-id>` 精确恢复，清理冲突参数并按 Worktree、来源/目录、当前筛选项目顺序选择配置；SSH Pi 恢复仍不支持。CLI 上下文、IME、ANSI、诊断和历史恢复已按职责拆分。（Refs #177）
- **SSH Agent Hook 动态数量校验**：主程序不再硬编码 Claude/Codex Hook 条目数量，改为校验 Agent 上报数量的非零、安全上限及已管理条目关系；兼容新增提问 Hook 的 Agent 和旧版 Agent，无需仅因 Hook 数量变化重新部署远端 Agent。
- **折叠侧边栏项目悬浮提示**：折叠侧边栏中的 Claude、Codex 等项目图标悬浮时统一显示项目名称，不再被厂商图标内置标题覆盖。（Refs #175）
- **Codex 终端换行快捷键**：终端会同时依据会话固化的 CLI 类型和当前可见 Codex TUI 识别运行态；从项目直启 Codex，或在新建普通终端中手动启动 Codex 时，换行组合键均严格遵循设置，不再额外要求 Alt 或 Ctrl。
- **Codex 工作区会话精确恢复**：从历史记录“继续对话”创建终端时立即把所选会话 ID 绑定到 Tab；本地或 SSH Hook 也会对账内存与持久化快照中的真实会话 ID，首次绑定、切换或磁盘快照缺失 ID 时立即自愈写入。关闭并恢复多个 Codex Tab 时分别生成携带各自明确 ID 的 `codex resume --no-alt-screen <id>`，不再因其中一个 Tab 回退 `--last` 而串到最近会话。
- **文件编辑器未保存修改保护**：修复通过编辑器标签关闭文件窗口时绕过未保存确认、导致草稿状态残留并使文件面板反复报错的问题；关闭或切换项目时会列出具体未保存文件，取消操作可返回编辑器继续保存。

## [V1.3.2] - 2026-07-27

### 新增

- **Codex / Claude 提问通知 Hook**：Codex `request_user_input` 与 Claude `AskUserQuestion` 触发前会通过精确 `PreToolUse` matcher 上报等待选择或回答通知，复用现有应用内、系统及第三方通知链路；本地、WSL、cc-switch 通用配置和 SSH Agent `0.1.4` 安装模板保持一致，旧安装会显示为部分安装并可通过重新安装升级。

- **SSH Codex 会话远程托管**：已停止的 SSH Codex 会话可从桌面宠物选择 Telegram、飞书、微信或企业微信进行托管；CLI-Manager 通过本机 cc-connect 和原生 OpenSSH 在原远端目录恢复同一 `cliSessionId`，复用 SSH Config、Agent、私钥、已保存密码、跳板机与代理配置，并在取消托管后恢复为本地 SSH 终端。托管前会先验证平台会话、SSH 凭据、远端目录和 Codex app-server，远端审批、完成及失败状态继续进入现有跨平台通知链。

### Git Diff 审阅

- Git 变更 Diff 弹窗新增按当前筛选顺序的文件与 Hunk 导航，支持 `F7` / `Shift+F7`、首尾边界提示、仓库相对路径、文件序号和增删统计；Split / Unified 显示模式会持久化并参与偏好同步，源码跳转可定位到当前 Hunk，且本地、WSL、SSH 与嵌套仓库共用同一审阅交互。
- Git Diff 弹窗可将当前文件固定到项目文件编辑器，支持多标签、实时刷新、跨文件/Hunk 导航以及整文件、Hunk、行级回滚；固定页与 Git 面板通过引用计数共享本地、WSL 或 SSH Transport，面板关闭、Workspan 切换和嵌套仓库同路径均不会串用上下文。
- Git Diff 新增精确比较、忽略行尾空白、忽略全部空白以及 3/10/20 行上下文选项，设置会持久化并参与偏好同步；本地 libgit2、WSL Git CLI 与 SSH Agent 返回一致语义，忽略空白时禁用 Hunk/行级回滚。SSH 默认选项兼容旧 Agent，非默认选项通过 Agent `0.1.5`、协议 `1.8` 的 `gitDiffOptions` capability 协商。
- Git Diff 行级回滚支持单击、Shift 连续范围、Enter/Space 和 Shift+方向键选择；Split 两侧独立维护选择锚点，选中状态具有非颜色标记与无障碍播报。Diff 弹窗改用标准焦点锁定和恢复，并在输入法组合期间忽略 Esc。
- Git Diff 超过 64 KiB 后改用 Worker 解析，按 Hunk 虚拟化并仅为已挂载 Hunk 生成高亮；超过 256 KiB 或 5000 行时关闭语法高亮，超过 768 KiB 或 20000 行时由 Desktop、WSL 与 SSH 统一拒绝且不提供部分回滚。旧 SSH Agent 缺少大小元数据时由 Transport 兼容补算，文件类型支持范围保持不变。
- Git Diff 弹框与固定编辑器统一跟随终端主题，工具栏补齐悬浮、按下、选中、禁用和焦点状态；移除内容区黑色圆角外框，并新增持久化自动换行开关，关闭换行后长行保持单行，Split 中线和左右宽度保持固定，由单一横向滚动条同步移动两侧内容。查看源文件成功后关闭弹框，Pin 成功后后续 Diff 默认直接在编辑器打开，固定页可恢复默认弹框方式。

### 修复

- 终端切换 Tab 时，右侧文件浏览器仅在本地目录、Worktree 目录或 SSH 主机/远端根目录实际变化后重新加载；相同目录复用已加载文件树，保留展开状态与滚动位置。
- **桌宠 Agent 状态与 SSH 托管识别**：Agent 终端改由 Hook/daemon 回合事件权威驱动，PTY 重绘和长期存活的 Codex/SSH 进程不再把已结束任务重新显示为“工作中”；缺少 `cliSessionId` 的 SSH Codex 会话会继续显示在托管列表中，并在明确停止后通过远端 Agent 历史进行唯一、限时且排除已占用 ID 的安全识别，无法唯一匹配时明确拒绝而不猜测。
- **SSH 托管状态门禁**：SSH Codex 会话仅在 Hook/daemon 明确上报完成或失败，或 PTY 已退出/出错时允许托管；Hook 未安装、事件丢失或恢复后状态未知时失败关闭，避免第二个 app-server 中断桌面进程仍持有的线程。预检继续只验证平台、SSH 与 app-server 基础链路，代理严格绑定原 `cliSessionId`，启动失败时恢复本地会话。
- **Windows 桌宠任务栏缩略图**：桌宠窗口首次显示后会重新应用跳过任务栏属性，避免部分 Windows 11 环境在冷启动时把预创建的桌宠窗口重新登记到任务栏；关闭后再开启与后续显示路径保持一致。
- **Claude / Codex 历史转换**：生成新会话的非破坏性转换不再复用删除、恢复操作的目标进程排他检查；Codex 正在运行时也可执行 Claude -> Codex 转换，共享 JSONL 索引改为单次追加写，SQLite 注册继续等待真实写锁。转换结果直接携带后端已解析的目标详情，并以写入后的真实 Claude 项目目录名作为项目键，不再因目标文件尚未进入索引或 Windows 目录大小写复用而报 `session_file_not_indexed`，也不会让“继续对话”误用转换前的 CLI。若目标 CLI 没有独立项目配置、但原 `cwd` 唯一命中项目目录，会直接执行目标 CLI 裸恢复命令，不再弹出项目选择框或泄漏原 CLI 启动配置。备份恢复仍保持运行态保护。
- **历史会话批量删除**：修复勾选范围包含 Subagent 子会话时批量删除必然失败并报 `history_subagent_mutation_not_allowed` 的问题。子会话由后端随主会话连带删除，不再单独进入删除队列；删除主会话后列表同步移除其子会话行，避免残留指向已删除文件的孤儿条目；仅勾选子会话时给出说明提示。
- **历史会话删除与列表刷新**：用户确认删除后不再因为机器上存在任意同来源 Claude/Codex 进程而报 `history_target_tool_running`，删除仍保留备份、失败回滚与手工恢复锁；备份恢复继续禁止在来源 CLI 运行时覆盖文件。索引就绪事件和手动刷新改为后台更新，保留已加载分页与虚拟列表高度，不再把滚动位置重置到顶部。
- **SSH 远程目录浏览卡顿**：只读文件与 Git bridge 改为请求驱动，主 Hook bridge 的长轮询会占用空闲槽，文件请求不再排在最长 2 秒的 Hook 轮询之后；已加载的远程目录在重复展开和路径定位时直接复用，并在关闭文件项目时释放对应 consumer。
- **设置页侧边导航滚动**：设置菜单超过当前窗口可用高度时自动显示纵向滚动条并支持滚动访问底部菜单；高度充足时保持原有布局，不显示多余滚动条。
- **终端文件与截图粘贴**：Windows 资源管理器复制一个或多个文件后，终端的 `Ctrl+V`、`Ctrl+Shift+V` 与右键粘贴会优先读取原生 `CF_HDROP` 文件列表，按当前 Shell 正确引用并插入绝对路径；截图工具写入的剪贴板位图也可通过 `Ctrl+V` 保存为 PNG 附件并粘贴对应路径，不再只能依赖 WebView 原生粘贴快捷键。
- **终端中文输入法组合文本**：Claude/Codex 等 TUI 刷新将硬件光标移到终端右侧时，IME 组合层会按真实输入锚点重新计算剩余宽度，避免完整拼音被裁剪后只显示最后一个字符。
- **终端鼠标选区与剪贴板历史**：Shell 或 TUI 开启鼠标上报后仍可直接拖选终端文本，按住 Alt 时才把鼠标点击和拖动发送给底层应用；文本复制优先通过 Tauri 原生剪贴板写入，避免 Windows 中可以粘贴但未进入 `Win+V` 历史。
- **Codex Hook 信任自动恢复**：当 Hook 事件与功能配置均已完整安装、但 Codex 的信任记录缺失、禁用或哈希过期时，状态检查会自动重建 CLI-Manager Hook 的信任记录，不再错误显示“部分安装”；真实缺少 Hook 模块时仍保留异常状态。
- **终端 Tab 悬浮信息**：开启对应设置后，默认单终端 Workspan 顶层 Tab 也会显示 CLI、Shell、项目、路径和 Session ID，不再因 Pane 内 Tab 被隐藏而失效；悬浮卡片背景、文字、边框和交互色跟随当前终端主题，各字段增加语义图标，Codex、Claude 等 CLI 显示对应厂商图标，路径与 Session ID 均可复制完整值。
- **终端工作区会话恢复接线**：重新接回启动检测与确认恢复入口；可在终端设置中选择“启动时询问”或“自动恢复”，且每个应用进程只处理一次，切换设置页或 StrictMode 初始化重入不会重复弹窗。恢复确认提示改为简洁的响应式单句，打开时默认聚焦“恢复”，可直接按 Enter 确认。daemon 存活会话优先 attach，Claude/Codex 继续使用原生 resume，普通 Shell 恢复滚动历史，并还原 Workspan 与 Pane 布局。
- **退出运行任务策略回归**：修复关闭按钮设为“询问”时，有运行任务会绕过已保存的“后台继续 / 最小化到托盘 / 终止任务退出”策略、始终重复弹窗的问题；窗口关闭、普通关闭确认后的退出与托盘退出现在统一消费同一设置，无任务时仍保留普通关闭确认。运行任务弹窗勾选“记住我的选择”后会先完成设置持久化再执行动作，设置页同时补齐“最小化到托盘”选项。
- **Codex Hook 信任状态兼容**：修复 Codex 已用单引号记录 `hooks.state` 后，CLI-Manager 按双引号形式追加同一信任键，导致 `config.toml` 出现 `duplicate key`、Hook 安装后无法刷新状态的问题；合并与状态恢复现在按 TOML 键语义识别两种写法，并自动折叠既有的 CLI-Manager 重复状态块，不影响用户自有 Hook。

## [V1.3.1] - 2026-07-23

### SSH

- SSH Git 面板与本地/WSL 复用同一套仓库、状态、Diff、暂存、回滚、提交、Fetch/Push/Pull、分支切换和冲突处理交互。Agent bridge 协议升级到 `1.7`，远程 Git 通过 `gitFull` capability 和独立串行 Git lane 执行；写操作不自动重试，项目根、仓库/文件路径、分支、Patch、symlink、输入大小和非交互凭据均在 Agent 边界重新校验，SSH context 未就绪时不会回落到本地 Git。
- 修复 SSH 项目终端的空本地 `cwd` 导致 Git 面板误报“当前终端未关联项目”，以及刷新已打开远程文件时漏传 Agent 文件上下文、错误调用本地文件命令并返回 `root_not_absolute` 的问题；Host 或 `remote_path` 变化会重建文件上下文并丢弃旧请求结果，文件与 Git 面板首次远程加载期间统一显示“加载中…”。携带 `gitFull` 的 SSH Agent 独立版本升级到 `0.1.1`，安装预览可正确识别协议 `1.6` 的 `0.1.0` Agent 并执行升级。
- SSH Agent 版本提升到 `0.1.2`，修复将合法的空 `repoPath` 误判为 `remote_git_path_invalid`；远程项目根仓库现在可以正常加载 Git 变更、分支和 Diff。
- SSH Agent 版本提升到 `0.1.3`，远程 Git 状态会把普通未跟踪目录展开到具体文件，并过滤由仓库列表单独管理的嵌套 Git 仓库；修复目录被显示为空名称文件、打开 Diff 返回 `remote_git_path_invalid` 的问题，未跟踪文件右键删除继续复用本地面板的二次确认与状态复核流程。

### 供应商管理界面
- 为供应商详情、属性和环境变量卡片增加边框及悬浮反馈。

### 优化
- **实时统计刷新**：实时统计面板的稳定状态轮询间隔调整为 5 秒，并继续按当前终端 `sessionId` 自动加载会话数据。
- **历史来源筛选**：会话历史的来源下拉列表显示对应 CLI 图标，并提高弹层背景不透明度，避免底层内容干扰阅读。
- **终端分屏拖拽性能**：分隔线拖拽改为按动画帧直接更新 Pane 与分隔线 DOM 几何，松手后再一次性保存最终比例，避免 React 逐帧重绘终端子树，使横向、纵向及嵌套分屏调整更跟手。
- **Workspan 分屏 Pane 样式**：开启 Workspan 后，分屏 Pane 的标题栏与操作按钮使用更紧凑的扁平样式；普通分屏和未分屏状态保持原有样式。

### 修复
- **桌面发布 SSH Agent 资源校验**：修复桌面发布在下载已签名 SSH Agent bundle 后错误要求尚未生成的 updater `latest.json`，导致 macOS、Windows 和 Linux 构建在打包前退出的问题；移除与发布流程重复的独立 `SSH Agent Check` 工作流，Agent 测试与 GLIBC 2.17 校验仍由发布工作流保留，打包完成后的 updater 元数据校验保持不变。
- **分屏与 Workspan 实时统计恢复**：本地 Hook 投递增加稳定事件 ID、有限重试和 daemon 去重；旧终端或外部 Grok/CLI 的事件在来源、项目/Worktree 路径与近期 PTY 活动可唯一定位时自动绑定，歧义场景保持空态，避免串到其他分屏。统计面板同时支持鼠标、触摸和键盘焦点跟随。
- **实时统计空状态闪屏**：无统计数据时，Claude Code 高频 Hook 回调仅静默刷新数据，不再把侧栏内容替换成“加载中”或旋转刷新图标；切换项目或来源后直接保持稳定的空数据卡片布局。
- **Codex `/clear` 后 Hook 失效诊断**：Hook 安装状态现在校验 Codex 的启用与信任哈希，避免配置存在但已被禁用或信任失效时仍显示“已安装”；本地 Hook 客户端失败时写入脱敏错误码，便于定位会话切换后无实时统计、Tab 状态和通知的问题。
- **分屏终端全屏范围**：分屏 Pane 的“终端全屏”只放大当前 Pane，不再联动全局沉浸式全屏，项目列表保持显示。
- **分屏终端初始输出丢失**：延后 PTY 输出订阅，避免 React StrictMode 的探测挂载提前消费启动提示符，修复新分屏必须输入命令后才显示内容的问题。
- **终端 Tab 拖拽预览样式**：拖拽 Tab 创建分屏时，预览保持与原 Tab 一致的尺寸、透明度、关闭图标及终端主题配色。
- **拖拽分屏终端空白**：终端跨 Pane 迁移时在布局卸载阶段提前保存缓冲区，并在快照恢复、刷新完成后再启用卸载快照和订阅 PTY 输出，避免 React StrictMode 探测挂载用空缓冲区覆盖有效快照。
- **Workspan 分屏 Tab 缺失**：分屏后的单会话 Pane 继续显示标题、关闭、拖拽、全屏和当前 Tab 还原操作；当前 Tab 还原会将其分离为独立顶层 Tab，Workspan 右键菜单则分离其中全部 Tab。
- **Workspan Tab 拖回顶层**：Pane 内终端 Tab 可拖到顶部 Workspan 标签或标签栏空白区，分离为独立顶层 Workspan，并按落点插入或追加；拖拽经过顶层标签栏时实时显示平滑移动的插入位置预选线。
- **文件搜索打开预览**：从文件搜索结果打开深层文件后，应用失焦再恢复时会补齐刷新目录链，避免搜索刷新把已打开文件误判为不存在并关闭预览。

### 调整
- **拖拽分屏落点**：将 Pane 四边的分屏识别区域扩大到 42%，让终端 Tab 与 Workspan 更容易拖拽分屏。

### 新增
- **供应商类型图标**：设置页的 cc-switch 供应商类型筛选现在复用项目 CLI 工具图标，Claude、Codex、Gemini、Grok Build、OpenCode 等类型可直接通过图标识别，未知类型使用统一兜底图标。
- **CLI 启动参数历史**：新建或编辑项目时，CLI 启动参数支持按当前 CLI 工具展开历史，并可按输入内容搜索全部历史；匹配结果按使用次数、最近使用时间排序且最多显示 10 条。新建或编辑成功后累计使用次数，克隆项目不显示历史且不累计；历史随偏好设置快照同步，恢复时按现有规则覆盖本地记录。
- **终端相对路径跳转**：终端“文件”工具栏开启时，Ctrl+单击项目或 Worktree 内的相对文件/目录路径可打开右侧文件面板；目录自动展开并选中，文件支持 `:行[:列]` 与 `(行,列)` 定位、高亮和选中。绝对路径仍保持打开系统资源管理器的原有行为。
- **桌面宠物菜单配置**：桌宠设置新增快捷操作菜单显示开关与悬停自动展开开关；关闭快捷菜单后仅展示任务卡片，关闭悬停展开后改用右键打开。普通任务和托管会话最多直接展示三张卡片，更多内容使用与桌宠主题一致的纵向滚动条。

### 新增
- 新增 `cli-manager-web-daemon` 独立 Web 设备桥接进程；Tauri 通过 loopback NDJSON 与其通信，WebSocket、配对 Token、历史上报和 operation 队列脱离桌面主进程运行。
- 设置“远程连接”改为纵向排列的“本机 cc-connect”和“Web 设备连接”两个独立入口，入口显示未配置、已配置或运行中状态；点击后分别在右侧抽屉中展示对应配置。
- 新增独立 `apps/web` React/Vite 工程，与 Tauri 桌面入口隔离；首批实现响应式工作台、浅色/深色/跟随系统主题、中英文切换、浏览器草稿和明确标识的演示数据，并提供根级 Web 开发、类型检查和构建脚本。
- Web P0-S2 新增独立 Rust 模块化单体服务与共享协议包：支持 Argon2 本地单用户登录、HttpOnly 严格同站会话、短期单次设备配对、设备/浏览器双 WebSocket、事件游标补传、服务端历史快照、幂等对话操作和桌面最终回执状态机；离线设备禁止新建操作，服务重启后设备状态统一回落为离线。
- Web 工作台接入真实认证、设备、历史和操作 API，支持会话过期、设备配对 Drawer、按用户隔离的 WebSocket 游标、断线重连、结构化 Prompt/Operation 时间线及按设备/项目/会话保存草稿；新增 `web:server:check`、`web:server:test`、`web:server:run` 根级脚本。
- Web 登录后新增桌面主机首页，集中展示全部已配对设备的在线状态、平台、版本和最后心跳时间；支持在线优先排序、实时状态更新、空状态直接配对，点击主机后进入现有工程工作台，并可随时返回主机列表。
- Tauri 桌面端新增 Rust 托管的 `/ws/device` 设备适配器：支持稳定设备身份、系统凭据存储、配对、心跳、自动重连、历史快照和有界 operation 队列；远程地址强制 `wss://`。Web 新建/继续对话显式携带项目上下文，桌面校验历史会话、项目/Worktree、CLI 来源、Hook、会话 ID 与原生/WSL 路径边界后启动 Claude/Codex，并以 `SessionStart`、`Stop`、`StopFailure` Hook 驱动 Prompt 提交和最终回执；SSH 继续排除。
- Web 管理能力新增 SSH、文件、Git、Worktree 与 Hook 五类统一入口，复用 `/api/operations` 和桌面现有 command/store；写操作、Git Fetch 与 SSH 新主机密钥需 Web 目标确认和桌面原生确认，路径由桌面历史与本地项目解析，结果会移除凭据、本机绝对路径和 OpenSSH 原始诊断。operation 通过服务端 ACK 保留到可靠回执，队列溢出和桌面执行中断会安全恢复或失败，不重复执行危险操作。

### 设计
- 新增 CLI-Manager Web UI/UX 首版设计文档，明确结构化对话工作台、项目/文件/Git、历史 Replay、分析、设备与设置的信息架构、视觉规范、响应式规则、状态设计和验收标准。
- 新增 Web 桌面主工作台、桌面分析看板和移动端对话三张 SVG 设计稿；本阶段仅交付设计资源，不修改产品代码或运行行为。
- 使用 `gpt-image-2` 补充桌面主工作台、桌面分析看板和移动端对话三张高保真 PNG 原型图，并在设计文档中关联 SVG 与高保真版本。
- 完成 CLI-Manager Web 全功能 UI 设计基线：新增 13 份专题文档，覆盖桌面数据上报、登录配对、结构化对话、项目/Worktree、文件/Git、历史/Replay、分析、设备、供应商/Hook、备份、设置、安全、响应式和状态验收。
- 使用 `gpt-image-2` 新增 29 张完整高保真原型，覆盖全局框架、桌面/平板/移动端、登录授权、对话关键状态及所有主要管理页面；不修改产品代码和运行行为。
- Web 后端架构确定为 Rust 模块化单体 + SQLite3：API、WebSocket 网关、业务、缓存和任务在同一进程分模块实现；SQLite3 使用 WAL、外键、busy timeout 和统一短事务写入，首版不依赖 Redis。
- 调研 LiveAgent Gateway WebUI 与 Orca Mobile：移动端采用响应式 Web/PWA，吸收对话优先、覆盖式侧栏、按需工具 Dock、缓存快照、深链接、Bottom Sheet、安全区和版本阻断等设计，不引入独立原生 App。
- 双主题设计补充两张已确认的浅色主页面原型（桌面和移动端），并固化其布局、颜色、卡片和输入区规范；其余浅色页面的 `gpt-image-2` 生成提示词已归档。
- 使用 `gpt-image-2` 完成深色 29 张与浅色 29 张 Web 高保真原型，并新增四张联系表总览，覆盖设计文档中的全部页面和关键状态。

### 修复
- 内置终端文件地址识别兼容 `/D:/path/to/file` 格式，点击时会按 Windows 绝对路径 `D:/path/to/file` 打开。
- **cc-switch 通用配置与本地托底保护**：Hook 与状态栏会先写入本地 CLI 配置，再自动尝试写入 cc-switch 通用配置；通用配置是切换供应商时合并到所有启用“应用通用配置”的供应商中的共享片段。未配置或未检测到 cc-switch 时，本地配置文件写入仍作为托底生效。Claude 状态栏保存/切换配置后同步 `common_config_claude.statusLine`，Codex 原生状态栏同步 `common_config_codex` 的 `[tui].status_line`，避免 cc-switch 切换供应商后状态栏配置丢失；Hook 同步继续仅写入 CLI-Manager 拥有的共享 Hook 配置。
- **终端命令提示 Tab 补全**：当 CLI-Manager 的命令提示 ghost 内容已显示时，Tab 会优先接受该提示并写入终端；只有没有应用内提示时才继续交给 shell 原生路径补全，避免误触发第一个目录补全。
- **Grok 实时统计会话隔离**：终端实时统计仅展示 Hook 绑定的当前 Grok 会话，不再在会话 ID 尚未绑定时回退到项目最近会话；精确会话在 catalog 尚未收录时直接读取对应 Grok 会话目录，后台索引刷新不再阻塞轮询。绑定和刷新期间保留稳定卡片骨架，避免右侧面板闪屏；“今日项目用量”继续按项目及其 Worktree 汇总。
- **Grok 历史恢复与 Hook 通知**：历史会话恢复现在能正确匹配 Grok 项目配置；Grok Hook 事件也会通过本地桥接校验并送达 CLI-Manager。审批通知改由 Grok 原生 `PreToolUse` 的危险写操作事件映射为 `PermissionRequest`，`bypassPermissions` 模式不会误报；解决原 `Notification` matcher 已显示触发但实际审批不送达的问题。
- **WebDAV SSH 项目恢复**：备份现会携带 SSH 主机分组、可移植主机配置、远程路径和项目主机绑定；恢复后无需重新创建主机或重新绑定项目。密码、凭据引用、私钥/自定义 SSH Config 路径及 ProxyCommand 仍不上传；目标设备缺少本机认证材料时明确降级为交互认证。
- **Codex 子任务窗格结束状态**：当子任务转录包含完成或中断终态但未收到 `SubagentStop` Hook 时，自动将窗格标记为已结束并按设置关闭；Hook 通知与子任务转录窗格统一使用配置的自动关闭时间。
- **PTY daemon 断连诊断与重连提示**：保留 `pty-daemon` 作为终端主链路不变，新增 WebSocket 连接、断开、心跳超时与重连过程日志；终端写入在可恢复断连时改为“连接已断开，正在尝试自动重连”的提示，不再只暴露裸 `PtyHost WebSocket disconnected`。
- **文件预览资源熔断**：项目文件浏览器不再预览视频；文本/其他文件超过 1 MiB、图片超过 5 MiB 或光栅图片超过 1200 万像素时会在读取和 Base64 转换前拒绝预览。本地、WSL/UNC 与 SSH 文件读取均增加后端兜底，避免大文件或高像素图片导致 WebView 卡死和 GPU 飙升。
- **新建终端 PTY 写入超时**：daemon 的 WebSocket writer 将 Attach Replay 拆为可调度帧，Replay 期间允许普通控制响应优先发送，避免大滚动缓冲区恢复时已执行的启动命令因确认响应延迟而误报 `PtyHost request timed out: write`。
- **远程 Codex 托管启动链路**：Windows 改用随应用打包的 GUI 子系统原生代理启动 Codex app-server，避免连接、对话和停止托管时弹出命令窗口；原生 shim 仅拦截首个子命令为 `app-server` 的调用，其他 Codex 命令继续透传参数、Provider 覆盖和退出码。macOS/Linux wrapper 会在内容写入或复用后统一校正为 `0755`，并在 PATH 注入前解析 wrapper 目录之外的真实 Codex 绝对路径，避免自递归启动。恢复会话时严格校验目标 Session，并压缩超过 cc-connect 扫描上限的恢复响应；API Key 仅通过子进程环境变量传递，不进入命令行参数或日志。
- **macOS Universal 辅助程序打包**：Universal 构建会同时合并 `cli-manager-daemon` 与 `cli-manager-codex-proxy` 的 Apple Silicon、Intel 产物，避免新增代理程序后 Universal 应用缺少对应架构二进制。
- **跨平台 Tauri 构建配置**：`macos-private-api` 仅在 macOS 目标启用，Windows/Linux 的直接 Cargo 检查与 Codex proxy 端到端构建不再因 macOS 专属 feature 和平台配置不一致而中断。
- **Windows Tauri 开发启动**：
pm run tauri dev` 会先构建随远程 Codex 托管使用的原生 app-server proxy，并同步 Tauri/Cargo runner 区域指定的 Rust target、release/profile 与 target-dir；第二个 `--` 后的应用参数不会影响 proxy 构建，避免开发版运行时缺少或读取错误目录的代理程序。
- **SSH 显式地址直连**：未配置跳板机的手工地址连接在私钥、密码、凭据引用和交互认证模式下不再读取无关的用户 `~/.ssh/config`，避免该文件 ACL/语法异常在认证前阻断连接；Agent 与 SSH Config 模式继续读取默认配置，以保留 `IdentityAgent` 和 `Host *` 等设置。Config 别名、跳板路由与用户明确选择的自定义配置文件继续按原逻辑生效。
- **后台探测进程树回收**：外部命令探测在 Windows 使用 Job Object、macOS/Linux 使用独立进程组；超时、等待失败或启动器提前退出时都会回收所属后代进程，避免真实 Codex 等后代继续运行或持有输出管道导致后台残留和等待卡死。
- **Worktree 创建失败诊断与防重入**：阻止同一项目同一任务名的自动、手动和分屏 Worktree 创建并发撞路径；Git 检出失败会保留最终错误信息，前端改为双语可读提示，不再产生未处理 Promise。
- 修复在终端 Tab 右键重命名普通项目 Tab 时，误把项目名称和同项目所有已打开 Tab 一起改名的问题；现在 Tab 重命名只作用于当前终端会话。
- 修复旧版历史索引数据库升级时，在补充 `scope_kind` 等字段之前提前创建依赖索引，导致刷新报错且会话无法打开的问题；现有索引数据会原地升级，无需用户手工删除缓存。
- 修复 WebDAV 恢复、ZIP 导入及恢复回滚把 SQLite 事务拆分到连接池的多个连接上，可能触发 `database is locked` 的问题；数据库域恢复现由 Rust 在单连接事务中原子执行。
- 修复 SSH Config 批量导入、主机/分组删除、CLI 配置目录保存及 Hook 集成记录把事务拆分到连接池不同连接，可能锁库或部分写入的问题；相关组合操作改由 Rust 单连接短事务执行，批量导入一次读取重复项，普通 SSH 操作不增加全局互斥。
- 修复 SSH 远程历史轮询、历史页刷新和加载更多并发时，重复请求造成额外写入、旧 generation 或旧分页游标覆盖新 catalog 状态的问题；相同请求会合并执行，落库按来源 generation 与游标单调更新。
- 修复 SSH 远程历史打开和翻页反复扫描远端目录、无变化仍重写索引，以及 catalog 与主库元数据并发写入时偶发 `database is locked` 的问题；已有完整索引直接分页，首次构建优先最近会话，本地缓存先展示再后台增量刷新，SQLite 写入统一为带 busy timeout 的 Rust 单连接短事务并返回分阶段错误码。
- 修复本地历史 catalog 刷新接近完成时，删除旧会话行会因缺少外键支撑索引而长时间占用写锁，导致 SSH 远程历史落库返回 `history_catalog_busy` 的问题；现有 `history-catalog.db` 会原地升级补齐索引，无需手动删除缓存。
- 修复从侧栏或历史项目筛选打开 SSH 项目时仍使用本地项目路径，导致远程项目历史未加载并混入本地收藏快照/旧会话的问题；远程历史列表现在只使用远程 sourceInstance 与远程项目路径，本地 favorite snapshot 不再补入 SSH 项目列表。
- 修复同一历史会话存在 `C:\...` 与 `\\?\C:\...` 两种 key 时，取消收藏只更新其中一条导致收藏快照残留的问题；取消收藏会按 source + sessionId 清理全部路径变体。
- 修复打开 SSH 项目历史用量统计时默认强制刷新历史索引并反复全量聚合，导致统计面板长时间读取、远程会话历史加载被拖慢的问题；远程统计现在默认读取已落库 catalog 与聚合缓存，只有手动刷新才强制同步，且按 `sourceInstanceId` 在 SQLite 层过滤。
- 修复应用刚启动后直接打开 SSH 项目会话历史时，远程历史命令早于 PtyHost daemon 就绪并返回 `daemon_unavailable` 的问题；远程历史命令现在会等待 daemon 初始化，空结果会再执行一次强制远端刷新，历史面板刷新 SSH 项目时也不再弹出本地“没有找到可同步的 Codex/Claude 项目”提示。
- 修复升级或重装 SSH Agent 后立即打开远程会话历史时，catalog 将可轮换的 Agent `installationId` 误判为远程来源变化并返回 `history_remote_identity_changed` 的问题；machine/user/source/config-root 不变时会原子更新安装元数据，真正的远端来源变化仍拒绝覆盖旧缓存。
- 修复 SSH 远程会话列表加载成功后，普通详情请求把缺失的 transcript 引用发送为 JSON 
ull`，导致已发布 Agent `0.1.3` 拒绝请求并返回 `history_request_invalid` 的问题；Desktop 现统一发送非 null 字符串，无需升级远端 Agent 即可打开详情。
- 降低第三方 HTTP/2 网络库在 debug 模式下的连接复位日志噪声，避免 GitHub 更新检查或连接池关闭时反复输出 `Connection::poll; IO error error=ConnectionReset`，应用自身调试日志仍保持可见。

### SSH

- 修复切换到 SSH 项目后文件、Git 变更、会话历史与实时统计面板加载完成却不展示或反复闪烁的问题；受支持的远程面板不再因会话切换被本地能力守卫关闭。
- 修复 SSH 项目 Tab 菜单与右侧工具栏“新建终端”重复执行项目 CLI 启动命令的问题；现在会在对应远程目录打开空 Shell。
- 修复 SSH Claude/Codex Hook 的第三方通知使用当前目录名或 `Unknown Project` 的问题；通知项目名改为绑定终端对应的左侧菜单项目名，并由 daemon 校验绑定后注入。
- 修复 SSH 实时统计重复加载整段远程会话历史、面板持续加载或闪烁的问题；Hook 绑定会话后按 session ID 与 transcript 引用直接读取单一会话，并隔离并发请求与过期结果。
- 修复 SSH 项目会话历史与历史用量筛选退化为全局范围的问题；项目选择使用稳定项目 ID，查询使用 `remote_path`，统计再以远程 `source_instance_id` 隔离不同主机与配置根，同名路径和空本地路径不再导致多个远程项目同时选中。
- SSH Claude/Codex 终端实时统计现复用同一 Agent history consumer 增量同步精确 session detail，并从现有远端 catalog 聚合今日项目用量；切换远端 Tab 不再调用本地 history、Git 分支或 Explorer API，断线时保留上次快照与缓存统计。
- Agent bridge 协议升级到 `1.6`；SSH 项目文件面板新增只读远端浏览，通过复用 bridge 懒加载目录、搜索文件名或文本并预览 UTF-8 文本与图片；只读 Git 面板支持远端仓库、状态、Diff、分支和 upstream/ahead/behind/asOf。Agent 对路径、symlink、遍历、Diff 大小和 Git 外部扩展实施限制，UI/store 拒绝所有远程写入、网络、凭据、Worktree、外部 Explorer、external diff 与 textconv。
- SSH Claude/Codex 项目现可在统一历史工作区按绑定项目读取远端会话：Agent 增量索引原生 JSONL，通过共享单写锁维护可重建派生索引；桌面端复用每主机 bridge，支持分页列表、全文搜索、按需详情/Diff、usage 摘要、删除 tombstone 与断线后的摘要缓存，不复制完整远端历史目录，也不把远端路径交给本地文件 API。
- Agent bridge 协议升级到 `1.3`，详情使用 256 KiB payload 分块并保持 1 MiB frame 上限；桌面端校验 request ID、分块顺序、总数、聚合 64 MiB 上限和整次请求 deadline。远端来源身份稳定绑定 machine/user/source/config root，不随 Agent 重装变化。
- Agent bridge 协议升级到 `1.4`，远端历史会话可在同一主机/用户/source/config root 上执行恢复前检查：重新确认原 JSONL、cwd 与 CLI 可用性，由 Rust 从结构化参数生成安全 resume 命令；同一客户端已有会话时直接跳转 Tab，其他 consumer 占用时阻止并发恢复，无匹配项目时可显式使用原远端目录创建 SSH terminal。

## [V1.3.0] - 2026-07-20

### SSH

- SSH 主机新增 Claude/Codex“CLI 配置目录（Hook 与历史）”设置，SSH 项目可单独覆盖；新建、分屏、复制、恢复等统一启动链路会按“项目覆盖 -> 主机配置 -> CLI 原生默认”解析，并安全注入 `CLAUDE_CONFIG_DIR` 或 `CODEX_HOME`。自定义目录仅接受绝对 POSIX 路径或 `~/...`，保存配置不会安装 Agent 或修改远端 Hook。
- 删除 SSH 主机时会先阻止活动终端和跳板机引用，再解除项目绑定；远端 Agent/Hook 不会被隐式卸载，已验证的远端集成身份保留为待重新绑定状态。
- 新增独立 `cli-manager-ssh-agent` 协议骨架以及每台 SSH 主机的显式 Agent 检测入口；交互终端与后台短连接复用同一套认证、跳板机、代理和 AskPass 参数。打开设置不会自动连接，只有点击“检测 Agent”才建立一次 `ssh -T` 短连接；登录提示、输出大小、Agent 身份、Linux x64/arm64 目标和协议主版本均经过有界校验，检测结果只保存脱敏的版本、协议、目标和路径元数据。
- SSH 主机“CLI 集成”新增 `cli-manager-ssh-agent` 安装、升级、回滚和卸载预览；桌面端复用当前 SSH 认证链上传 Linux x64/arm64 签名制品，Agent 通过安装锁、discovery record、版本目录及 `current/previous` 原子链接完成切换，默认拒绝降级并在失败时恢复旧链接。发布流程同步生成 Minisign 签名 manifest 与可审阅的 POSIX `install-ssh-agent.sh`，支持 HTTPS 和显式受信 HTTP 镜像、自定义安装目录、size/SHA-256 校验及 dry-run；这些操作均不修改 Claude/Codex Hook。
- SSH 主机“CLI 集成”现可按 Claude/Codex 及项目覆盖目录独立检查、预览、安装、升级和卸载远端 Hook；Agent 返回规范化配置根、实际 `settings.json` / `hooks.json` / `config.toml` 路径和指纹，通过锁、备份 journal、原子替换及复读校验保留第三方字段、顺序、matcher、symlink 和用户自有 Codex feature。默认目录仅在明确确认安装后创建，自定义缺失目录拒绝，Agent 卸载会阻止遗留自有 Hook。
- SSH Claude/Codex 终端注入按主机、客户端、项目、Tab 和 bridge epoch 隔离的非敏感绑定；普通 SSH/IDE/tmux 启动因缺少绑定而快速 no-op。只有有效配置根已验证为 Hook `installed` 且 Agent 身份仍匹配时，每条活动主机配置才复用一个 daemon Agent bridge；断线事件进入 24 小时、10000 条或 32 MiB 的主机/客户端隔离 spool，重连后按 sequence 补发、ACK 删除、event id 去重并显示 gap 告警；远端路径不会交给本地 transcript API 或第三方通知。

- SSH Hook 边界复审：远端 Hook 事件仍可进入本地 Replay 的事件列表，但远端 `cwd` 只作为不透明引用保存，不会被当作本地项目路径或触发本地 Git 快照；SSH PTY 创建链路在 Rust 侧同时忽略供应商启动参数。Hook spool 的 gap 记录也计入字节配额，已保存 Hook 状态的 symlink 卸载会校验旧 canonical 根，避免误操作改指后的目录。
- SSH Agent bridge 升级为 protocol `1.1`：全局最多 4 条常驻 bridge、2 条并发连接/重连，preamble/hello/响应均有硬超时，10 秒 heartbeat 与 1/2/5/10/30/60 秒抖动退避负责断线恢复；旧 bridge socket 支持自动接管重试，最后一个 Host 会话关闭时会取消并回收 SSH 子进程。Hook spool 改为逐条有界读取与流式 ACK，损坏或超大记录不会被静默删除。

### 新增
- **Pi Agent Hook 桥接与实时统计**：Hook 设置新增 Pi Agent 桥接，安装 TypeScript Extension（`~/.pi/agent/extensions/cli-manager-hook.ts`）上报 `session_start` / `agent_start` / `agent_settled` 生命周期事件；HTTP 桥接识别 `source=pi`，绑定 `sessionId` 后终端侧栏可读取 Pi 会话实时 Token 统计。支持按模块安装/卸载、配置目录选择、简中/繁中/英文界面，以及侧栏 Hook 状态灯与自动修复流程。
- **SSH Config 主机导入**：SSH 主机设置可从原生 Windows、Linux、macOS 的默认 `~/.ssh/config` 或用户选择的配置目录扫描具体 `Host` 别名，预览来源、跳过重复项、多选并批量导入到指定 SSH 分组，完成后提示成功、失败和重复跳过数量；支持递归 Include、通配符、BOM、CRLF/LF 和循环检测，目录或配置异常时整体失败且不产生部分数据。自定义目录通过机器本地 `config_file` 引用，连接测试、远程目录查询和 PTY/daemon 启动统一传递 `ssh -F`，该路径不进入同步、导出或普通日志；WSL 配置不在本次支持范围。
- **繁体中文界面支持**：设置中的界面语言新增 `繁體中文`；`auto` 语言检测支持 `zh-TW`、`zh-HK`、`zh-MO` 与 `zh-Hant`。现有 `zh-CN` 文案通过 OpenCC 映射生成 `zh-TW`，覆盖设置、统计看板、历史会话、桌面宠物联动、关闭按钮两类弹框与常见提示文案；桌宠窗口中的状态、操作按钮、宠物名称与目标标题也会按 `zh-TW` 显示，并对少量简繁同形词做繁中术语覆写（例如桌宠状态“工作中”），同时保留英文文案与 24 小时制时间格式。
- 终端中的 HTTP/HTTPS、OSC 8、文件与目录链接支持悬停类型图标，并统一改为 `Ctrl + 单击`打开，普通单击不再误触。
- 历史会话项目同步弹窗支持批量忽略和单项目快速忽略；批量操作需要二次确认，已忽略项目会持久化并在后续 Codex / Claude 扫描中不再提醒。
- **cc-connect 微信与企业微信接入**：远程连接新增微信个人号原生 ilink Token、应用内扫码授权，以及企业微信 WebSocket 智能机器人配置；凭据保存在 Windows 凭据管理器中，托管配置仅引用环境变量。
- **Codex 会话远程托管**：可从桌面宠物选择已停止的本地 Codex 会话与已配置平台进行托管；托管期间终端显示锁定状态，取消托管后按原项目、工作目录与 Provider 恢复本地会话。
- **远程任务通知**：托管任务支持完成、失败、权限请求、可调间隔进度和长时间状态未知提醒，统一投递到当前托管平台。

### 调整
- 设置页将“桌面宠物”移动到倒数第三，位于“开发者”上方。

### 修复
- **终端 Tab 切换焦点回归修复**：活动终端会等待渐进重绘的隐藏遮罩解除后再自动聚焦，修复切换普通 Tab、Workspan、分屏 Pane 或从历史页返回后仍需点击终端内容区才能输入的问题，同时避免非活动分屏抢占键盘焦点。
- **Grok Build 启动命令修复**：内置 CLI 工具的启动命令由错误的 `grok build .` 修正为 `grok`。
- **Windows 内部终端环境与退出清理修复**：新建 PowerShell、PowerShell 7、CMD、Git Bash 终端时刷新当前 Windows 用户环境，应用启动后新安装的 CLI 可直接通过最新 `PATH` 解析，同时保留 daemon 临时路径以及项目与 Provider 显式环境变量的覆盖优先级；正常退出且没有运行任务时统一关闭 daemon 中的全部 PTY，避免空闲或隐藏 Shell 导致 daemon 持续驻留，选择“转入后台”时仍保留任务继续运行。
- 修复 Pi Agent Hook 完整安装被错误判定为部分安装、同名用户扩展可能被覆盖，以及单轮运行重复上报状态的问题；冲突文件现在会保留并在设置页和侧边栏显示本地化错误，AI 回放也会正确标识 Pi Agent 来源。
- **历史同步启动行为修复**：移除 Claude/Codex 启动时自动生成并注入 `synced-history-context` 文件的逻辑；历史同步启动不再覆盖用户手动调整的项目名称和分组。项目同步成功后自动记入项目忽略列表，后续扫描不再重复展示。
- **终端字体选中状态回归修复**：终端字体的当前值、内置候选和全部系统字体候选统一使用终端字体栈规范化规则，修复选择已安装字体后被误标为“当前自定义（保留）”的问题；系统字体名称会先按单个 CSS 字体族序列化，兼容空格、中文、逗号及其他标点。
- **历史项目同步防重复执行**：同步按钮执行期间保持禁用，并在 Store 入口增加重入保护，阻止界面状态刷新前的连续点击重复创建项目或写入同步状态；同步成功或失败后可再次执行。
- 修复终端侧边栏实时统计第一次打开后停留在空态、不会立即自动刷新的问题；面板首次激活时会主动重新拉取当前会话统计。
- SSH 主机编辑器的认证方式、跳板模式、跳板主机和 SSH Config 导入目标分组统一改用应用主题化下拉框，修复 Windows 深色主题下原生选项菜单显示为白底、文字对比异常的问题。
- 修复 Claude Code 与 Codex 历史目录切换到 WSL 后，多个配置根的索引任务并发写入同一缓存数据库并触发 `database is locked`，导致历史刷新持续显示上次缓存结果的问题。
- 修复终端 URL、OSC 8、文件和目录链接仅检查鼠标抬起事件的 `ctrlKey`，导致部分 WebView2 场景下 `Ctrl + 单击`无响应的问题；现由终端统一跟踪 Ctrl 按键状态，并在窗口失焦时重置。
- 修复 WSL Codex 子任务发现被错误配置目录覆盖、将 `$HOME` 误拼成 `$HOME/sessions` 的问题；现在优先从当前 Hook 的父转录路径提取 `.codex/sessions`，仅在父路径不可用时才回退配置目录或 WSL HOME。
- 修复 Codex 启动时 OSC 10/11 颜色响应超过探测窗口后泄漏到输入框的问题：本地 Windows/WSL 改由 Rust PTY 层即时回复，SSH 仅过滤不回复，前端与 Replay 不再产生 PTY 输入副作用，并支持主题颜色运行时同步。
- 修复深色终端侧边面板中 Codex 来源徽章的 OpenAI 单色图标使用应用主题文字色，导致图标与黑色背景对比不足的问题。
- 修复 WSL 默认 Shell 为 zsh 时 Codex rollout 通配符被提前展开、导致子任务执行期间始终发现失败的问题；子任务转录的 WSL 命令统一通过 `wsl.exe --exec` 传递原始参数，并覆盖 Claude/Codex 两类通配符回归测试。
- 增强 WSL Codex 子任务转录诊断日志：记录 rollout 重试次数、累计耗时、后续间隔、停止原因、Hook 身份字段与最终内容源，并限制高频轮询仅在关键轮次落盘，便于排查“分屏已出现但文字延迟显示”。
- 修复 WSL Codex 子任务分屏在长任务执行期间无法及时发现 rollout、接近结束时才一次性显示文字的问题；发现重试现在持续到订阅成功、子任务结束或分屏关闭，并统一兼容 `\\wsl.localhost`、`\\wsl$`、`\\?\\UNC\\wsl*` 与 Linux 路径，避免 Codex 配置路径已包含 `sessions` 时重复拼接目录。
- **Pi 实时用量读不到**：Pi 会话日志的 `usage` 字段为 `input` / `output` / `cacheRead` / `cacheWrite` / `reasoning`（非 Claude 的 `input_tokens` 风格），原先解析器无法识别；且 Pi 扫描路径未把消息级 token 汇总到会话 `usage`。现已兼容 Pi 字段别名，并从消息汇总会话统计。
- **Pi 侧栏用量延迟闪烁**：Hook 已完成通知但侧栏 Token 要等 catalog 索引 TTL / 10s 轮询才出现。现改为绑定 `sessionId` 或回合结束时立即刷新，等待用量时 2s 快轮询并强制刷新索引，miss 时不清空已有数据。
- **cc-switch 通用配置与本地托底保护**：Hook 与状态栏会先写入本地 CLI 配置，再自动尝试写入 cc-switch 通用配置；通用配置是切换供应商时合并到所有启用“应用通用配置”的供应商中的共享片段。未配置或未检测到 cc-switch 时，本地配置文件写入仍作为托底生效。Claude 状态栏保存/切换配置后同步 `common_config_claude.statusLine`，Codex 原生状态栏同步 `common_config_codex` 的 `[tui].status_line`，避免 cc-switch 切换供应商后状态栏配置丢失；Hook 同步继续仅写入 CLI-Manager 拥有的共享 Hook 配置。
- **远程 Codex Provider 与恢复链路**：为 cc-connect 子进程注入项目 Git 信任配置并强制使用登记 Provider；恢复大型会话时保留原始上下文和 Session ID，取消托管后不会重复拼接旧的 resume 参数。
- **远程通知最终状态修复**：长任务的状态未知提醒不再终结通知状态机，后续真实完成或失败事件仍会覆盖并发送准确结果。
- **远程通知取消与脱敏修复**：每次通知重试前重新校验完整 handoff 身份，取消或替换托管后立即丢弃旧通知；状态文件仅保存安全错误码，诊断输出会过滤平台凭据、Provider API Key 与 daemon Token。
- **Windows 终端创建崩溃修复**：Tauri CSP 精确放行 xterm 图片插件所需的 WebAssembly 编译；图片插件在旧版或受限 WebView2 中加载失败时会记录告警并降级，不再中断基础终端初始化，同时未开放通用 `unsafe-eval`。
- **历史会话项目筛选高亮**：从左侧项目打开会话列表时，项目筛选树改为优先按 `projectId` 高亮，避免同工作目录下多个项目条目全部被选中；打开筛选菜单时自动展开选中项父分组，并将高亮项滚动到可视区中部。
- **模型价格同步相似匹配**：同步缺失价格时，本地带后缀的模型名（如 `grok-4.5-build-free`）可在远端存在基座价（如 `grok-4.5` / `xai/grok-4.5`）时进入候选列表；新增 dash-token 前缀基座匹配，并改进 fuzzy 打分混入 token containment。基座/模糊匹配仍仅作候选，不自动写入价格。
- **模型价格候选行对齐**：同步候选确认中的远程价格下拉与「确认应用」按钮统一高度并底边对齐。

## [V1.2.9] - 2026-07-18

### 新增
- **SSH 远程项目与远程终端（Issue #145）**：设置页新增 SSH 主机管理，支持 SSH Config、Agent、私钥、密码/交互认证、跳板机、ProxyCommand、连接诊断和远程目录浏览；“新增终端”可在本地项目与 SSH 远程项目间切换。远程项目通过结构化 Launch Plan 交由 Rust 安全生成 OpenSSH 参数，可在远程目录启动 CLI、使用分屏与 Workspan、由 daemon 托管并恢复连接状态。文件、Git、Worktree、本地历史、Hook、统计和供应商切换在 SSH MVP 中统一禁用并明确提示，系统资源面板继续标注为本机资源；同步与导入保留远程项目路径但不携带主机凭据或私钥路径，目标设备需重新绑定 SSH 主机。
- **独立崩溃日志与跨进程诊断**：新增 `~/.cli-manager/logs/crash.log` 独立滚动日志，覆盖 Rust panic、React/浏览器未捕获异常、Promise 拒绝、WebGL context loss、启动失败及 PTY daemon 崩溃；对无法即时捕获的原生/WebView/强制终止，会在下次启动通过运行标记记录异常退出，并附带最近文件预览、终端/分屏、Shell、Worktree、窗口状态与脱敏后的操作上下文，便于定位随机退出原因。
- **项目菜单与侧边栏控制（Issue #157）**：项目树支持“全部 / 已开启”过滤，可在设置中隐藏过滤控件；目录右键菜单可批量停止当前目录及子目录的内置终端，并沿用终端关闭确认设置；新增可配置的 `Ctrl+B` 快捷键展开/收起项目侧边栏，终端全屏时会先退出全屏。
- **桌面宠物（PR #153）**：新增独立悬浮窗桌面宠物，可在主窗口外显示；设置页提供启用/关闭、宠物选择、尺寸（小/中/大）、置顶、锁位置、显示状态/会话名、全屏终端时自动隐藏、重置位置等选项。宠物情绪跟随终端 Tab 与后台任务状态联动（执行中 / 待处理 / 完成 / 失败 / 空闲 / 休眠），支持任务列表展示与点击跳回对应会话。
- **桌面宠物包与图鉴**：支持 `.clipet` 宠物包（ZIP + `manifest.json` + png/webp/经清洗 svg），内置 CLI 小猫并预置 terminal-robot / pixel-fox / mint-slime；设置页可浏览图鉴、下载安装、本地导入与卸载。安装前校验包大小、校验和、`minAppVersion`、归档结构与资源安全（拒绝 HTML/JS/可执行文件/路径穿越）。
- **Codex Pets 兼容**：可发现并加载本机 Codex Pets 精灵图包（`codex-sprite` 引擎），与 CLI-Manager 自有宠物一并出现在已安装列表；外部 Codex 宠物不支持应用内卸载。
- **桌宠工作动画可调**：桌面宠物设置新增工作时上下抖动开关和 0–5 px 幅度滑块，默认关闭；开启后可按偏好叠加位移，关闭或设为 0 时仅保留宠物包自身动画。

### 新增
- **版本化项目与设置备份**：原覆盖式 WebDAV 同步升级为不可变历史快照，支持云端列表、删除、按设备保留最近 10 份、五个数据域选择恢复、本地 ZIP 导入导出、恢复前安全快照与一次撤销；退出时仅在内容变化后备份，网络失败保留 outbox 并在下次启动重试。备份保持明文，并明确排除设备设置、终端会话/分屏/Workspan/滚屏、背景图、桌宠资源和外部 Claude/Codex/cc-switch 数据。

### 修复
- 内置终端文件地址识别兼容 `/D:/path/to/file` 格式，点击时会按 Windows 绝对路径 `D:/path/to/file` 打开。
- 修复新建 SSH 远程项目时，SSH 主机选择框的空占位选项被转换成非法 Radix Select Item，导致弹窗运行时报错的问题。
- 重构 SSH 主机新增/编辑界面：按基本信息、认证、跳板与代理、连接设置、初始化分区配置；补齐连接来源切换、认证字段联动、跳板/ProxyCommand 生效模式、前端校验和连接诊断展示。
- 修复 SSH 认证方式切换后仍携带旧私钥参数的问题；SSH Config 改由系统配置完整托管，Agent、私钥、密码和 Keyboard-interactive 分别生成独立 OpenSSH 参数，并支持从 SSH 主机列表直接打开交互终端。
- SSH 主机编辑器改为固定高度的单页滚动表单，顶部标签随滚动自动切换，认证、路由、连接和初始化信息可在同一弹窗内连续编辑。
- SSH 密码支持保存到 Windows Credential Manager、macOS Keychain 或 Linux Secret Service；新增一次性 AskPass 本地通道向系统 OpenSSH 提供密码，SQLite、日志、同步数据和命令行均不保存明文密码。
- SSH 主机支持多级分组树、分组下拉搜索选择和列表内新建子分组；新建主机默认“用户/密码”，测试结果显示在测试按钮旁，SSH 远程项目允许使用“用户/密码”主机进行路径检测和目录浏览，项目列表不再额外显示 SSH 徽章。
- 优化 SSH 远程项目表单的远程路径输入区，“浏览”和“检测”按钮改为同一行并排展示。
- 修复 SSH 主机列表加载失败时一直显示“加载中”的问题；空列表会进入空态，分组表等新增结构暂时不可读时会结束加载并显示加载失败原因。
- 修复当前数据库未完成 `ssh_host_groups` / `ssh_hosts.group_id` 迁移时 SSH 分组无法创建的问题；SSH 主机页会幂等补建分组表、分组列和索引，并将旧 `group_name` 自动回填为根分组。
- **退出时已完成 CLI 任务判定修复（Issue #142 / PR #154）**：开启“退出时也检测已完成的任务”后，仅将 Claude/Codex Hook 明确标记为已完成或失败的会话纳入退出处理；普通 Shell 命令结束不会被误判为 CLI 任务，关闭开关时继续只检测原有运行中任务。
- **Worktree 今日项目用量聚合修复（Issue #137 / PR #155）**：主项目与 Worktree Tab 使用一次后端多路径统计请求展示相同的项目合计；父目录与嵌套 Worktree 同时命中时按唯一会话统计，避免 Token、费用和会话数重复累加，并支持当前 checkout 尚无历史会话时显示项目今日用量。
- **文件浏览器 Gitignore 规则修复（Issue #147 / PR #156）**：项目根 `.gitignore` 改用标准 Gitignore 语义匹配，修复嵌套目录规则、根路径锚点、通配符和否定规则判断错误；Windows 本地与普通 UNC 项目按大小写不敏感匹配，WSL/POSIX 项目保持大小写敏感；创建、修改或删除 `.gitignore` 时会自动重载，文件缺失或不可读时继续使用内置默认规则，忽略目录仍归入“已折叠文件”，忽略文件保持隐藏。
- **默认日志输出降噪**：将 Git/历史扫描、子 Agent transcript、ccusage、WebDAV、文件监听等常规诊断日志由 INFO 调整为 DEBUG；daemon 缓冲区因容量上限被淘汰时改为 WARN，同时保留关键生命周期和工作区修改日志。
- **历史会话恢复项目菜单优化**：项目配置选择弹窗支持按目录分组展开与折叠，搜索时自动展开匹配结果；关闭按钮调整为轻量圆形图标样式，减少突兀底色。
- **PTY 会话查询日志降噪**：`pty_daemon_sessions` 查询结果与 daemon 不可用日志由 INFO 调整为 DEBUG，避免正常轮询信息占用默认日志输出。
- **历史消息批量选择优化**：进入批量删除模式后，可直接点击整条可编辑消息进行选中或取消，不再必须点击单独的选择框，并支持 Enter / Space 键切换选择。
- **项目多选右键菜单精简**：右键当前已选项目时仅保留取消选择、启动已选、批量修改 Shell 和删除已选，避免单项目操作与批量操作混杂。
- **Codex 终端颜色响应泄漏修复**：实时 OSC 10/11 前景色与背景色查询合并为一次有序 PTY 回复；后台恢复和断线重连的历史 Replay 只过滤查询、不再向当前 Codex 输入框重新注入颜色响应。
- **WSL Hook 与 cc-switch 数据库环境兼容**：Claude/Codex Hook 配置目录与 cc-switch 数据库位置不再强制同环境；Windows 版可为 WSL CLI 配置同步 Windows 数据库，也可通过对应 WSL 发行版内的 SQLite 安全读取和事务更新 WSL 数据库，避免 UNC 直写造成锁与 WAL 风险。
- **历史会话缺失项目恢复修复**：恢复会话未找到匹配项目时不再直接报错，改为展示全部项目和“使用新窗口”；使用新窗口会先进入历史会话工作目录，再执行 Claude/Codex 恢复命令。
- **终端缩放滚动位置修复**：横向尺寸变化触发 xterm 历史行 reflow 时，使用临时 marker 跟踪用户正在查看的首行，并在 xterm 完成异步视口同步后恢复位置，避免侧栏、分屏或窗口缩放把滚动条推到顶部；位于实时底部和 alternate buffer 的终端保持原有行为。
- **Tauri 开发 WebView2 启动修复**：Windows 下 
pm run tauri dev` 为子进程注入独立的 WebView2 用户数据目录，避免已安装生产版仍运行旧 WebView2 时，dev 因运行时环境冲突而创建窗口失败，同时继续共享项目、设置和 SQLite 数据。
- **VS Code 终端替换正确性加固**：补齐 Attach replay/attached/live 写入屏障，未提交输出由 `TerminalProcessManager` 持有并可在 Pane 卸载重挂后继续写入；初始与断线重连 Replay 均按历史尺寸串行写入，完成当前容器 fit 后才释放 live 输出，历史 resize 不再误发给 live PTY。关闭失败会以 tombstone 阻止重连复活，并取消最后会话关闭后的待执行重连，避免残留空闲 WebSocket/心跳。WebSocket 增加鉴权、请求和心跳超时；daemon 改为独立 writer queue、原子 create、递增 resize sequence 与磁盘 spool，慢客户端不再持全局锁阻塞其他会话，后台会话也不会被 UI active list 对账误杀。
- **WSL Codex 子 Agent 分屏输出修复**：Codex rollout discovery 透传 WSL 发行版与父 transcript 路径，优先沿父会话定位真实 sessions 根，否则在 Linux `$HOME/.codex/sessions` 内通过 `wsl.exe` 查找子会话；兼容 Linux、`\\wsl.localhost`、`\\wsl$` 与 Windows 配置目录转换，修复不同 WSL 用户及并行子任务分屏长期停留在 PENDING 的问题。
- **Claude 状态栏 Powerline 符号修复**：WebView 直接加载应用内置符号字体，不再依赖 Windows 用户字体缓存，修复实时预览、Powerline 选项和应用内终端中的分隔符与端帽显示为方框的问题。
- **后台终端恢复输出与图标修复**：daemon attach 将回放快照与实时订阅注册收口为同一临界区，前端在 PTY 输出监听就绪后再恢复并按顺序写入回放与实时帧；恢复后的 Claude/Codex Tab 保留 CLI 启动元数据用于图标识别，但不会重跑启动命令。
- **终端标签切换焦点修复**：终端仅在 Tab 同时激活且可见后的下一动画帧获取焦点，修复普通 Tab、Workspan 与分屏切换后需要再次点击才能输入的问题，同时避免可见但未激活的分屏抢焦点。
- **终端分屏拖拽与重绘性能修复**：拖动顶层 Workspan Tab 悬停其他 Workspan 500ms 后自动激活目标，恢复继续拖到 Pane 边缘高亮并分屏的路径；Tab 拖拽预览改为脱离终端布局的半透明 Portal 图层，直接跟随 dnd-kit 活动状态，减少启动延迟和拖尾，并将 Pane 边缘预选范围扩大到外侧约三分之一，无需贴到边框才识别；隐藏 Tab 切回时先等待 xterm 自然恢复完整 viewport，仅在两帧内没有完整渲染时强制刷新，避免大片空白、等待后续输出或每次切换都从上到下整屏重绘；侧边栏拖动改为 DOM 宽度实时预览、松手后一次提交状态和持久化，同时移除 Pane 几何动画，保留大缓冲区纵向 resize 立即、横向 reflow 100ms 防抖策略。

### 终端
- Tab 右键菜单将“保存会话”置于“新建终端”上方，并简化该菜单文案。
- **VS Code 终端架构替换**：终端统一经 `TerminalProcessManager` 管理，WebView 使用鉴权二进制 WebSocket 直连 PtyHost daemon；输出采用 5ms 合并、序列号与 100000/5000 字符 ACK 背压，attach 使用尺寸化 Replay 保证回放与实时输出有序交接。隐藏终端持续解析输出，仅按需释放 WebGL；横向 resize 在大缓冲区下按 100ms 防抖。Windows 底层改为直接 ConPTY API，macOS/Linux 改为 `openpty` 与进程组，移除 `portable-pty` 和 Tauri Base64 输出事件生产路径，同时保留分屏、全屏、Workspan、后台续跑、快照、CLI resume、IME、输入提示、主题、图片和搜索等现有能力。
- **终端回滚行数自定义开关**：设置页新增默认关闭的“自定义回滚行数”开关；关闭时统一使用 9000 行，开启后可在 1000–50000 行之间调整，并继续支持已有终端热更新而不重启 PTY。
- **调整终端命令历史入口**：删除终端右侧工具栏中的“历史命令”入口及其设置开关，终端输入不再新增应用命令历史；“设置 -> 命令提示”页面、历史统计/清理、历史建议、模板、内置 AI CLI 命令、路径补全与可选 AI 提示保持不变。

### SSH 新增
- **桌面宠物（PR #153）**：新增独立悬浮窗桌面宠物，可在主窗口外显示；设置页提供启用/关闭、宠物选择、尺寸（小/中/大）、置顶、锁位置、显示状态/会话名、全屏终端时自动隐藏、重置位置等选项。宠物情绪跟随终端 Tab 与后台任务状态联动（执行中 / 待处理 / 完成 / 失败 / 空闲 / 休眠），支持任务列表展示与点击跳回对应会话。
- **桌面宠物包与图鉴**：支持 `.clipet` 宠物包（ZIP + `manifest.json` + png/webp/经清洗 svg），内置 CLI 小猫并预置 terminal-robot / pixel-fox / mint-slime；设置页可浏览图鉴、下载安装、本地导入与卸载。安装前校验包大小、校验和、`minAppVersion`、归档结构与资源安全（拒绝 HTML/JS/可执行文件/路径穿越）。
- **Codex Pets 兼容**：可发现并加载本机 Codex Pets 精灵图包（`codex-sprite` 引擎），与 CLI-Manager 自有宠物一并出现在已安装列表；外部 Codex 宠物不支持应用内卸载。
- **桌宠工作动画可调**：桌面宠物设置新增工作时上下抖动开关和 0–5 px 幅度滑块，默认关闭；开启后可按偏好叠加位移，关闭或设为 0 时仅保留宠物包自身动画。
- **新建终端弹框重构**：本地项目与 SSH 远程项目统一为简洁的纵向表单，移除原有突兀的 Tab 布局；SSH 分组选择改为无横向滚动条的多级树结构，并支持从主机分组直接新建 SSH 主机。
- **SSH HTTP/SOCKS5 代理配置**：代理设置改为 URL + 禁用开关，新增应用内原生 HTTP CONNECT/SOCKS5 stdio 代理助手；启用代理时优先于跳板机，并在连接测试中单独展示代理握手阶段。
- **SSH 连接诊断弹框**：连接失败与首次主机密钥确认使用独立日志弹框，提供固定的复制、关闭和“信任新密钥并重试”操作区，保留完整 OpenSSH 详细日志并提供复制成功反馈。

### SSH 修复
- **SSH 代理握手卡死修复**：代理子命令在继承 AskPass 环境时优先分流，远端到 OpenSSH 的每批二进制数据立即刷新，修复 SOCKS5 连接停在 `expecting SSH2_MSG_NEWKEYS`、`UNKNOWN port 65535` 等问题。
- **SSH 密钥与认证流程修复**：首次连接显式确认后仅使用 `StrictHostKeyChecking=accept-new` 保存新密钥，变化的密钥继续阻止；密码连接同时支持 `password` 与 `keyboard-interactive`，测试和真实终端使用一致的认证参数。
- **SSH 测试超时修复**：连接测试监听 OpenSSH `Authenticated to ...` 事件并在认证成功后立即结束，不再等待远端命令退出；超时时按认证阶段显示完整错误日志。
- **SSH 项目启动配置修复**：新建、分屏、复制和重建 SSH 终端会自动继承项目 `startup_cmd`，未配置时回退到 `cli_tool + cli_args`，并同步项目环境变量；启动命令只执行一次，不注入本机 Provider 覆盖。
- **SSH 启动输出可见性修复**：初始化或启动命令执行后进入继承环境的非登录交互 Shell，避免重复加载远端 MOTD/登录脚本并掩盖 `ls` 等命令输出。
- **远程目录浏览容错**：空白浏览路径自动规范为根目录 `/`，相对路径与 `..` 路径显示中英文友好提示，不再直接暴露 `ssh_remote_path_invalid` 等内部错误码。
- **代理与分组交互修复**：修正“禁用代理”开关的输入状态；SSH 分组下拉框限制横向溢出，主机目录补充“新建 SSH”入口。

## [V1.2.8] - 2026-07-14

### 新增
- **文件编辑器多编码文本兼容**：项目文件预览、编辑、内容搜索和 Git Diff 支持自动识别 UTF-8/BOM、UTF-16 BOM 及 GBK、Big5、Shift_JIS、Windows-125x 等常见文本编码；保存时保持原编码和 BOM，遇到原编码无法表示的新字符时阻止写入，避免乱码或静默转码。非 UTF-8 Diff 为保护原始字节禁用行级与 Hunk 级回滚，整文件 Git 操作保持可用。
- **第三方 Hook 通知（Issue #134）**：Hook 设置页新增“三方 Hook 通知”，支持配置多组 DingTalk、Feishu、WeCom、Bark、PushPlus、WxPusher、ServerChan、Telegram、ntfy、Gotify 和 Custom HTTP 通知目标；CLI-Manager 收到 Claude/Codex Hook 后由实际接收端异步批量 fan-out，支持按事件筛选、测试发送、平台业务码判断和少量 emoji 摘要文案。远程通知只发送 CLI 来源、项目名、事件、时间和通知 ID，不发送 Prompt、终端输出、绝对路径、session/tab id 或 transcript；第三方请求失败不会阻塞 Hook 204、本地 toast、系统通知、终端状态更新或 daemon 后台任务。

### 历史与统计
- **历史用量分析全屏看板**：历史用量分析改为应用窗口内全屏工作区，Token / 费用趋势独占中间整行，底部按项目排行、模型排行、24 小时活跃和 Token 构成四列展示，并保留原有筛选、下钻和其他统计能力。
- **本地请求日志**：历史用量分析新增“请求日志”页签，直接增量同步本机 Claude/Codex 会话日志中的 usage 事件到 CLI-Manager 自身数据库，支持来源、项目、模型、会话、日期筛选、分页、手动刷新和历史会话跳转；不调用、不读取、不依赖 cc-switch。
- **ccusage 全屏看板**：ccusage 看板改为应用窗口内全屏布局，重排现有趋势、峰值摘要、Token 构成、热点图和模型排行，不增加数据源、指标或交互功能。

### 设置
- **Claude Code 状态栏中文标签与上下文组件**：实际状态栏为数据组件增加中文短标签，Git 分支显示 `⎇ <branch>`；上下文进度条升级为 16 格，并在同一组件内显示已用量、上下文上限和百分比；Powerline 首组件左侧保留三个空格，其他间距保持紧凑。
- **Hook 桥接独立开关**：Claude Code 与 Codex CLI Hook 桥接可分别关闭；左下角 Hook 状态灯、自动修复和快捷重装只检查已启用的桥接，避免仅安装一种 CLI 时状态灯持续显示黄色。关闭后自动折叠对应桥接的模块、配置路径和安装操作，但不会删除现有 Hook 配置。

### 终端
- **Workspan 自定义名称**：顶层 Workspan 右键菜单新增“重命名工作区”，通过应用内弹窗设置并持久化自定义名称；提交空白名称后恢复单会话终端标题或多会话 `Workspan · N` 默认标题。

### 修复
- **历史会话恢复参数修复**：详情页与右键菜单恢复会话时会先匹配来源和目录对应的项目配置，并继承项目 CLI 启动参数、供应商覆盖、环境变量与 Shell；存在多个匹配配置时通过项目来源风格的搜索分组弹窗选择，不再静默使用缺少启动参数的裸恢复命令。
- **顶部标题栏双击切换修复**：移除拖拽区域重复注册的双击最大化逻辑，统一交由 Tauri 原生拖拽区域处理，修复窗口最大化时双击顶部留白会先还原又立即最大化的问题；普通窗口双击最大化和标题栏按钮行为保持不变。
- **终端搜索高亮修复**：终端内搜索（Ctrl+F）命中项直接显示黄色高亮，不再因 SearchAddon 定位时创建的选区盖住装饰而先显示为蓝色选中态、需点击别处才转黄；搜索期间临时透明化选区背景，关闭搜索后恢复正常的手动选区颜色。
- **终端搜索框二次聚焦修复**：搜索框已打开、焦点被终端夺走后再按 `Ctrl+F`，搜索框会重新获得焦点并全选内容，不再因搜索状态未变化而无法聚焦。
- **终端文件路径打开方式调整**：点击终端输出中的文件路径时统一使用 Windows 资源管理器打开所在文件夹并选中文件，不再切换到内置文件浏览器或调用系统默认应用打开文件；自动剥离 `:行号`、`:行号:列号` 及其后的源码片段，避免把定位信息误当成文件名。
- **历史用量分析全屏布局修复**：移除用量概览内容区的最大宽度限制，使统计卡片和图表铺满应用窗口；隐藏内容区横向与纵向滚动条，同时保留滚轮和键盘滚动；Token 构成明细移到饼图下方，并统一同排统计卡片高度，避免宽屏留白、内容溢出和卡片底边错位。
- **终端 Ctrl+C 中断修复**：Windows PTY daemon 启动时不再创建 detached/new process group，仅隐藏控制台窗口，恢复 ConPTY 对 Ctrl+C 控制事件的正常投递；有文本选区时仍执行复制。
- **终端 OSC 路径模块缺失修复**：补齐终端工作目录解析模块，恢复 Vite 开发启动，并按运行平台处理 OSC 7 的 Windows 盘符、UNC 与 macOS/Linux 本地路径，避免实时统计使用错误项目路径。
- **终端切换渐进重绘修复**：保留隐藏终端恢复时的积压输出续写和整视口刷新，在 xterm 完成整屏渲染前临时隐藏绘制层并通过超时兜底恢复显示，避免切换终端时出现从左上到右下的可见重绘，同时不重新引入偶发白屏。
- **WSL Codex 历史会话兼容修复**：历史查看与恢复回读按 rollout 的 `cwd` 校准真实项目，避免把日期年份误当项目而报 `session_file_not_indexed`；历史缓存会按当前配置根过滤旧的 Windows Codex 条目，避免切到 WSL 后误报 `session_file_outside_history_scope`；转换到 WSL Codex 时写入 Linux rollout 路径并停止从 Windows 跨 UNC 写入 Codex WAL 状态库，避免 `codex_state_register_failed: database is locked`。
- **Tauri 开发启动修复**：移除仓库根目录误放的 Rust 与 Tauri 配置副本，恢复 CLI 对 `src-tauri` 项目的正确识别，并统一解析 dev/local 自定义配置路径，修复 
pm run tauri dev` 在 `cargo metadata` 阶段把仓库根目录当作缺少 `src/lib.rs` 的 Rust crate 而启动失败。
- **Codex 供应商通用配置解析修复**：切换 Codex 供应商时按 TOML 合并 `common_config_codex` 与供应商 `config`，不再把 Codex 通用配置误当 JSON 解析，修复 AnyRouter 等供应商提示“配置解析失败、无法应用”。
- **Codex 供应商重复配置修复**：合并通用配置与供应商配置时按 TOML 键语义识别单双引号等价表头，避免 Hook 状态表被重复写入 profile 并触发 `duplicate key`。
- **Codex 供应商切换 CODEX_HOME 修复**：切换 Codex 供应商时不再把 `CODEX_HOME` 重定向到 `~/.cli-manager/providers/codex` 隔离空目录，改为将生成的 profile 写入用户真实 Codex home（自定义目录或 `~/.codex`），与用户的 `config.toml`、`auth.json` 同处，修复切换后丢失账号认证与基础配置的问题；`codex --profile <name>` 仍按 `$CODEX_HOME/<name>.config.toml` 加载，WSL/Bash 下注入的 `CODEX_HOME` 会转换为 `/mnt/<drive>/...`；切换时自动清理遗留在旧隔离目录的 `cli-manager-*` profile。
- **Mantine 全局上下文修复**：在应用根节点挂载 Mantine 主题 Provider 并全局加载组件样式，修复终端工作区渲染应用内输入弹窗时因缺少 `MantineProvider` 导致的“界面渲染失败”。
- **应用内输入与确认框统一**：状态栏配置命名、导入冲突、未保存内容切换、配置删除、Powerline 字体安装和终端背景移除统一使用应用内主题弹窗，移除 WebView `window.prompt` 与 `window.confirm` 系统式对话框。
- **Worktree 今日项目用量统计修复**：实时统计按当前 Worktree 实际路径聚合当天用量，不再因只使用历史会话的 `project_key` 而遗漏 Worktree 中产生的 Token 与费用。
- **本地路径打开权限修复**：项目、Worktree 和终端路径统一通过 Rust 命令调用系统文件管理器或默认应用，不再依赖 WebView opener 路径 scope，修复 `open_path not allowed by ACL` 及 `Not allowed to open path` 错误。
- **历史统计入口无响应修复**：修正全屏统计面板被共享样式覆盖为相对定位的问题，点击侧边栏历史用量分析后可正常显示看板；同样适用于 ccusage 全屏看板。
- **鼠标侧键切换 Workspan 修复**：Workspan 默认开启且当前工作区只有一个会话时，鼠标前进/后退侧键和 Tab 切换快捷键会切换到相邻 Workspan，不再因仅在当前 Pane 树内循环而停留在原标签。
- **终端背景图状态栏可读性修复**：开启背景图时，在终端底部增加随终端主题明暗和现有遮罩强度自适应的渐变可读性遮罩，并提高 ANSI 色块内前景文字的最小对比度；背景图模式下会同步增强终端默认前景色和常用灰色 ANSI 文本颜色，避免 Claude Code 状态栏文字落在复杂图像或深色块上时看不清。未启用背景图的终端保持原样。
- **WebDAV Worktree 同步修复**：WebDAV 与本地同步 payload 补齐 active Worktree 记录及项目 Worktree 配置字段，旧同步包缺失 `worktrees` 时按空列表兼容；解决 Worktree 子目录记录上传/下载后丢失的问题，已丢弃或 missing 的 Worktree 不进入同步。
- **WebDAV 冲突处理修复**：点击“保留本地”成功上传后会清除冲突状态；点击“使用远程”会应用远程数据并回写当前设备快照，避免重启后同一冲突再次出现。
- **WebDAV Worktree 缺失目录拦截**：从远端恢复 Worktree 后会立即校验本机路径，不存在的目录标记为 missing，并阻止打开终端、文件面板、资源管理器或依赖安装终端。
- **同步配置迁移备份修复**：启动迁移旧数据目录时不再把废弃的 `webdavPassword` / `hasPassword` 键反复合并回 `.cli-manager/sync-config.json`，避免生成大量 `sync-config.json.backup-*` 文件。
- **项目右键菜单图标区分**：项目“重命名”保留铅笔图标，“修改”改用设置图标，避免两个相邻操作使用相同图标。
- **请求日志筛选与表格布局优化**：历史用量分析的请求日志将日期范围与其他查询条件放到同一行，统一居中显示汇总卡片、表头和数据单元格，并增强浅色主题下汇总卡片的边框层次。
- **文件浏览器与文件预览交互修复**：启用 Workspan 时，文件预览恢复为独立顶层工作区，不再并入当前终端 Workspan；“已折叠文件”聚合行不再错误触发项目根目录右键菜单，避免右键后移动鼠标导致文件树漂移。
- **文件浏览器折叠目录统一聚合**：已加载子目录中的默认折叠目录和手动忽略目录统一归入文件树底部的单一“已折叠文件”聚合行，并显示相对路径，避免每个父目录重复出现局部聚合行。
- **Hook 审批强制切换窗口修复**：Codex/Claude 触发 `PermissionRequest` 时不再强制把桌面焦点抢回 CLI-Manager。daemon 仅在没有已连接前端（应用已退到后台继续执行任务）时才自动拉起应用处理审批；应用正在运行时事件照常送达前端弹系统通知，由用户主动点击才切回并定位到对应终端。点击通知激活目标时也仅在窗口未聚焦时才切换窗口，避免在其他应用工作时被 Codex 修改代码的误报 `PermissionRequest` 打断。

## [V1.2.7] - 2026-07-12

### 设置
- **内置 Claude 状态栏配置器**：设置页新增“状态栏”，内置 ccstatusline-zh v2.2.23 配置格式与组件目录，支持三行布局、组件搜索/增删/拖拽、颜色与自定义组件属性、Powerline、实时预览、旧配置一次性导入，以及安装/卸载 Claude `statusLine`。状态栏由 CLI-Manager 自身 `__statusline` 子命令运行，不再要求单独安装 Node、Bun 或 ccstatusline-zh。
- **Codex 原生状态栏可视化配置**：同一设置页可读取和编辑 Codex `config.toml` 的 `[tui].status_line`，覆盖模型、上下文、额度、Git、Token、权限、会话和任务进度等原生项目，支持可视化启用、排序、预览和保存，并保留配置文件中的其他表与字段。
- **状态栏设计器 V2**：Claude Code 与 Codex 改为独立工具工作区，分别保留草稿和编辑状态；页面升级为组件库、布局画布、属性面板三栏结构，Codex 原生项目支持拖拽排序。底部实时终端预览可调整宽度并切换任一内置终端主题，编辑器本身跟随应用浅色、深色及主题配色。
- **Codex 预览还原度修正**：Codex 实时预览按原生 footer 的语义分组使用终端主题色渲染项目，分隔符使用弱化色，并将内容区收敛为单行底栏高度；示例模型、会话 ID、路径、运行状态和 Fast 状态同步贴近实际 Codex TUI。
- **Claude Code 组件库补全展示**：组件库按核心、Git、Jujutsu、Token/缓存、上下文、会话/额度、环境/Worktree、自定义和布局分类展示 ccstatusline-zh v2.2.23 的全部 85 个组件，补充组件 ID、分类数量、总数和搜索空状态，避免长扁平列表造成组件缺失的错觉。
- **Claude 状态栏布局交互优化**：Claude 与 Codex 状态栏排序改用项目现有的 `@dnd-kit` Pointer Events 方案，绕过 Tauri Windows 文件拖放对 HTML5 `draggable` 的接管；Claude 组件库移除目标行 Tab，点击组件时直接添加到中间画布当前选中行，并支持从组件库拖到指定行或组件位置；已有组件继续支持同行排序、跨行移动和空行落点。
- **Claude 状态栏预览与组件库修正**：抽取供应商与状态栏共用的 `SettingsListItem`，组件库使用与 cc-switch 供应商列表一致的边框、悬浮和信息层级，并按分类折叠展示（仅核心默认展开，搜索时自动展开命中分类）；布局选中行改为加深边框而非深色填充。组件库高度按内容自适应，组件属性可切回全局设置；实时预览使用当前终端字体保留真实 Powerline 字形，补齐 ANSI256/TrueColor 解析并按 `colorLevel` 对齐 ccstatusline-zh v2.2.23 主题色板。
- **状态栏多配置与整库迁移**：Claude Code 与 Codex 分别支持保存多份命名状态栏配置、保存即应用、复制、重命名、切换和非当前配置删除；首次启用会读取用户现有配置，外部修改可另存为新配置。支持将两端配置库整体导出为版本化 JSON，并在导入时逐项处理同名冲突，配置内容不包含供应商密钥或其他 CLI 设置。
- **状态栏预览与 Powerline 完整配置**：Codex 实时预览移动到“Codex 原生状态栏”标题下方；Claude/Codex 预览增加本地化状态名称。颜色属性升级为颜色块与中英双语名称；Claude 补齐 Powerline 字体检测/确认安装、组件对齐、跨行主题延续、分隔符、起止端帽，以及 Nord、Nord Aurora、Monokai、Solarized、Minimal、Dracula、Catppuccin、Gruvbox、One Dark、Tokyo Night 和 Custom 主题。

### 终端
- **Worktree Tab 标题简化**：Worktree 终端 Tab 仅显示任务名，不再重复显示主项目名称；新建、分屏、历史恢复和范围内新开终端保持一致。
- **文件路径快捷打开**：终端输出中的 Windows、UNC/WSL UNC 及可转换的 Linux 绝对文件路径支持点击；项目或 Worktree 内文件使用内置编辑器打开，其他文件回退到系统默认应用。
- **暂时停用鼠标点击输入定位**：由于通用 PTY 无法直接设置 PowerShell、Bash、Claude Code、Codex 等行编辑器的内部光标，长文本定位仍会产生可感知延迟；现取消点击事件注册，保留最短路径定位实现与测试，后续可在具备可靠直接定位方案时重新启用。
- **Workspan 开发开关**：设置 -> 终端 -> 终端行为新增默认开启的“Workspan开发”。关闭后隐藏顶层 Workspan Tab 栏，恢复单一 Pane 树和 Pane 内终端 Tab；切换时保留活动分屏与全部 PTY，会将其他 Workspan 会话追加到活动 Pane，重新开启后当前布局整体作为一个 Workspan。
- **Workspan Tab 导航增强**：顶层 Workspan Tab 补齐右键关闭、重命名及批量关闭菜单；Tab 全部可见时隐藏右侧下拉按钮，超过栏位后隐藏原生横向滚动条，并在下拉列表中只展示当前视口外或被裁剪的工作区；切换隐藏工作区后，当前激活 Tab 会自动滚入可视区域。
- **合并侧边面板 Tab 联动**：合并实时统计、系统资源、时间轴、Git 变更与文件面板时，顶部 Tab 跟随终端工具栏显隐开关过滤；当前 Tab 被关闭后自动切换到首个可用项，全部关闭时收起面板，宽度不足时仅显示图标避免文字挤压。
- **CPU 小猫高负载加速**：CPU 使用率超过 45% 后额外平滑缩短奔跑周期，负载越高越显急促，低负载区间保持原有速度变化。

### 修复
- **后台任务按钮悬浮提示样式统一**：终端工具栏中的“后台任务”按钮移除浏览器原生 `title` 提示，改为复用工具栏统一的自定义 tooltip 样式，与“命令面板”“Git 变更”等按钮保持一致。
- **PTY daemon 自举启动修复**：PTY 守护进程改为由主程序以 `__daemon` 模式自举拉起，不再依赖单独的 `cli-manager-daemon` 二进制或 sidecar 打包；安装版、GitHub Actions 构建与本地启动统一复用同一个应用可执行文件，用户无需额外下载文件，macOS 也随主应用一并签名/公证，避免因找不到独立 daemon 文件而误退回 in-process。
- **终端 Tab 切换重绘优化**：终端从隐藏状态恢复时仅在布局稳定后执行一次尺寸适配与全视口刷新，不再跨多个动画帧重复强制重绘，减少 WebGL 画面从左上到右下逐块出现的现象。
- **系统资源网络折线间距优化**：网络图表高度增加到 80px，上传与下载折线保留 20px 纵向间距，并分别按自身历史峰值动态缩放，低速下载也能显示趋势波动；右侧速率与流量数据区固定为 80px，左侧图表占用剩余宽度。
- **系统资源 CPU 拓扑显示修复**：系统资源面板分别读取并显示物理核心数与逻辑线程数，不再将逻辑处理器数量误当作物理核心数；CPU 明细按逻辑线程展示使用率。
- **文件浏览器悬浮提示配色修复**：文件路径、Git 状态及顶部操作按钮的悬浮提示改为使用应用主题背景、边框与文字颜色，不再显示浏览器原生提示框配色。
- **终端操作侧栏悬浮提示配色修复**：会话历史等操作图标的悬浮提示改为使用终端侧栏主题背景、边框与文字颜色，不再显示浏览器原生提示框配色。
- **供应商切换完整配置修复**：Claude 与 Codex 切换供应商时会合并 cc-switch 通用配置和供应商配置（供应商优先）；Claude settings 保留完整 JSON，Codex profile 保留完整非密钥 TOML 配置，不再因只提取 env、模型和地址等少数字段导致配置丢失。Codex 密钥仍仅通过终端环境变量注入。
- **状态栏 Powerline 分隔符显示修复**：内置完整 Nerd Fonts Powerline 符号字体，安装时不再联网克隆字体仓库；Windows 注册并即时激活字体，Linux 刷新字体缓存，macOS 使用当前用户字体目录，同时补充符号字体回退、安装后重启提示及下拉框已选值的专用字体覆盖，避免状态栏分隔符、起止端帽下拉和预览显示方框乱码。
- **状态栏 CC Switch 通用配置保护**：安装或卸载 Claude 状态栏时同步更新 CC Switch `common_config_claude`，仅管理带 `__statusline` 标记的状态栏并保留其他字段、Hook 与第三方状态栏；数据库不可用时不阻断 Claude 本地配置更新。
- **实时统计最新变更文件识别修复**：最新变更卡片不再让无法识别路径的 `unknown-file` 覆盖有效记录，改为按操作时间展示最近三个真实变更文件及对应增删统计。
- **macOS 旧系统设置页「界面渲染失败」修复**：remark-gfm 依赖的自动链接正则使用了 lookbehind 语法，构建产物在不支持该语法的旧 WebKit（macOS Safari 16.4 之前的 WKWebView）上首次渲染 GFM Markdown（如设置 -> 更新的版本说明）即抛 `RegExp` SyntaxError，且重开设置必现。现运行时检测 lookbehind 支持，不支持时退回基础 Markdown 渲染（表格/自动链接降级、正文照常）；并为所有 Markdown 渲染增加局部错误边界，渲染异常只降级该块为纯文本，不再炸掉整个设置页。

### Linux
- **Wayland/NVIDIA 白屏与卡顿治理**：WebKitGTK 创建前按用户设置和环境变量分级应用图形兼容策略，Linux 主窗口改为首屏就绪后显示，慢启动会展示当前加载阶段或超时错误，不再长期停留在空白窗口；终端 WebGL context loss 后稳定回退，NVIDIA Wayland 后台终端会延迟释放隐藏的 WebGL 上下文。
- **AUR 包装支持**：新增 `cli-manager-bin` AUR 模板和 AUR distribution 标记；AUR 安装会关闭应用内下载安装入口，后续版本统一通过 AUR helper 或 pacman 更新。正式包在 V1.2.7 Linux `.deb` 发布后生成校验和并提交。

### 设置
- **终端会话恢复开关与环境隔离**：设置 -> 开发者新增“恢复上次终端会话”，可关闭启动恢复提示；`tauri dev` 改用独立的 `sessions.dev.json`，不再读取或覆盖安装版 `sessions.json`。
- **Worktree开发开关**：设置 -> 开发者新增“Worktree开发”，关闭后新增/编辑项目不再显示 Worktree 配置区域；打开已有同项目终端的项目时直接普通启动，不再提示或自动创建隔离 Worktree，已有项目配置和 Worktree 数据保持不变。
- **Linux 图形兼容模式**：设置 -> 开发者在 Linux 下新增自动、系统默认、禁用 DMABUF、禁用加速合成四级策略；自动模式仅在 Wayland + NVIDIA 专有驱动环境应用 explicit-sync workaround，并提供可复制的图形诊断信息。
- **终端预览位置优化**：设置 -> 终端中的终端预览在宽屏右侧栏固定展开；窗口变窄回到单列/中间区域时，预览会进入“终端主题库”分组并显示在主题颜色板前。
- **终端主题分组切换**：设置 -> 终端中的终端主题库新增通用分段 Tab，支持按浅色、深色筛选独立终端主题，并可切回“跟随系统”使用当前系统主题色配置对应的终端配色。
- **更新后设置保留修复**：统一设置、会话、同步和外部会话同步记录的持久化路径到 `.cli-manager` 数据目录，并在启动迁移旧 Tauri 数据目录时只补缺失项、不覆盖已有用户值；设置写入改为立即落盘，终端辅助面板宽度也改由 `settings.json` 保存，降低更新或重启后恢复默认值的风险。

### 终端
- **Worktree 右键新建终端**：侧边栏 Worktree 节点右键菜单新增“新建终端”，行为与项目节点一致：在 Worktree 目录打开纯净 Shell（不带 CLI 启动命令），紧凑/外部终端模式下改为调起系统终端，开启按项目聚焦终端时自动切换到该 Worktree 范围。
- **选区删除重复内容修复**：修复选中终端输入中的一段文字删除后，剩余内容有时会重复出现一份（像被再粘贴回来）的问题。根因是清行用的 Ctrl+U 在 bash/PSReadLine/Claude Code 等行编辑器中只删除光标之前的内容，光标不在行尾时（点击移动过光标、Shift+方向键选择后右键复制中断等）行尾残留与重写文本拼接；现清行前先把光标移到输入末尾，鼠标选区删除、全选删除和全选后输入替换三条路径均已修正。
- **WebGL 字形乱码自动恢复**：修复应用长时间置于后台（锁屏、显示器休眠、GPU 驱动重置）后终端中文字形错乱或消失、需手动缩放窗口才能恢复的问题；应用回到前台时自动重建 WebGL 字形图集，快速切换窗口不受影响。
- **PTY 守护进程与后台任务中心（Issue #123 Phase 2）**：新增 `cli-manager-daemon` 独立守护进程托管 PTY，会话在应用真退出后继续运行，重启后优先 attach 回放而不是重建或重复执行启动命令；Windows 使用 Job Object 兜底回收 daemon 子进程树，dev/安装版使用独立发现文件和 sidecar 打包，用户无需单独下载 daemon。退出确认合并为单个弹窗，支持“退出应用，任务在后台继续执行”“最小化到托盘”“终止任务，退出应用”；右侧工具栏新增后台任务中心，可查看、恢复、丢弃或删除后台任务，任务完成后仍保留到用户手动处理，状态由 daemon hook 记录区分执行中、待处理、已完成和失败。
- **退出时任务转入后台继续执行（Issue #123 Phase 1）**：退出应用（关闭按钮或托盘退出）时若检测到运行中的终端任务，弹窗提供"转入后台继续执行 / 仍然退出"选择；转入后台后窗口隐藏、任务在托盘常驻继续运行，完成或需要确认时发送系统通知（后台模式下绕过聚焦抑制与通知开关），点击通知或托盘唤回窗口画面连续；新增"退出时有任务运行中"设置（询问 / 转入后台 / 直接退出，默认询问），弹窗支持记住选择。
- **全局拖拽响应优化**：终端 Tab、Workspan、工具栏、项目树和设置卡片统一缩短拖拽启动距离与排序动画；Workspan 相同落点不再重复刷新分屏预览，隐藏 Pane 不参与碰撞检测；文件浏览器拖拽预览改为逐帧更新 DOM transform，后台隐藏终端也不再处理无效的原生文件拖放坐标换算，减少拖拽时的迟滞和拖尾。
- **Workspan 多终端工作区**：新增顶层 Workspan 标签管理；普通终端各自作为独立顶层标签，标签栏内拖拽用于排序，指针进入终端 Pane 后停止标签排序，并在外侧方向区域显示左、右、上、下分屏预览，中心区域保持无操作，兼顾排序与分屏的可控触发。多终端标签显示 `Workspan · N`，普通单会话分屏不再显示标签头，多视图 Pane 保留紧凑切换条；会话归属、布局、比例和活动状态会随关闭后恢复流程持久化。
- **关闭后恢复终端工作区会话**：关闭 CLI-Manager 再次打开时，若检测到上次遗留的终端标签会弹窗询问是否恢复。确认后一次性还原全部标签（顺序、选中项、关联项目一致）。
- **AI Replay 重构为 AI 进展**：终端侧栏默认按用户对话轮次聚合展示当前动作、工具/MCP/Skill、文件变更、验证结果、子任务、异常和最终回复，移除占用首屏的会话大卡片、统计卡片及固定底部详情区；完整 Hook 事件保留在可搜索、可筛选的“详细日志”中，滚动条、对话 Markdown/表格和快照文件列表配色均跟随终端侧栏主题，代码快照 Diff、回滚与 Fork 继续可用。
- **终端输入选区操作增强**：支持使用 `Shift + ←/→` 扩展或收缩输入选区；删除输入行中间的选中文字后，光标保留在删除位置，不再跳到剩余文本末尾。
- **Claude/Codex 文件粘贴快捷键可配置**：设置 -> 快捷键新增“Claude/Codex 粘贴文件”，默认仍为 `Alt+V`，可改为 `Ctrl+V`；仅 Claude Code / Codex 终端会拦截该快捷键并触发原文件粘贴入口，普通终端粘贴行为保持不变。
- **子任务分屏流式输出**：Claude 子任务在启动阶段即订阅独立 transcript 推导路径，Codex 子任务在 rollout 文件尚未生成时进行有界重试，文件出现后立即持续增量展示，不再普遍等到任务完成才回填；路径处理兼容 Windows、WSL、Linux 与 macOS，并保持父会话 transcript 隔离。
- **Workspan Tab 栏底部分隔线移除**：移除顶部 Workspan Tab 栏下方多余的横向边框，恢复原有的无分隔线视觉样式。
- **Tab 右键菜单文案精简**：终端 Tab 右键菜单中的“重命名终端”选项不再拼接当前终端名称，中英文菜单项统一只显示操作本身。
- **时间轴面板文案调整**：AI Replay 中文名称改为“时间轴”，并移除面板顶部历史会话入口文字和持久化状态文字，顶部操作区更简洁。
- **系统资源面板历史保留修复**：侧栏切换到其他面板或关闭资源监控后，不再清空 CPU/网络/GPU 的历史采样数据；同次应用运行内重新打开时，趋势图会在原历史上继续追加。
- **系统资源用量文字对比增强**：内存和磁盘卡片右上角的“已用 / 总量”文字改为已用值提亮、总量保持灰色，方便一眼区分已用与总容量。
- **系统资源 CPU/磁盘卡片文字微调**：CPU 卡片右上角百分比从大号加粗改为与内存、磁盘卡片一致的小号常规字；磁盘用量明细整体右靠，圆点、标签、数值参照内存图例分列对齐，数值颜色改为与内存百分比一致的灰色，“已用/可用/类型”标签列相对数值再向左移一些，数值位置不变。
- **实时统计空态优化**：当前 Codex / Claude 会话暂未匹配到历史记录时，实时统计侧栏改为保留会话、Token、趋势、模型、工具和今日用量等空占位卡片，不再只显示单行“暂无会话记录”提示。
- **CPU 小猫变速修复**：侧栏底部 CPU 小猫的奔跑速度改按跑动频率随 CPU 占用线性变化（约 1.67 秒/圈 → 0.31 秒/圈），日常低占用区间的提速肉眼可见；打开系统资源面板期间小猫继续自行采样，不再冻结在打开面板前的旧速度与颜色。
- **命令模板项目下拉可读性修复**：侧边栏命令模板新建/编辑表单选择项目时，选中项与悬停项使用当前侧边栏皮肤强调色，避免白色背景遮住浅色文字；经典终端皮肤使用绿色，不再错误继承终端 ANSI 蓝色。
- **按项目聚焦终端切换重绘修复**：按项目聚焦终端开启后，切换项目只更新终端可见性和分屏布局，不再在主布局与隐藏容器之间反复销毁、快照和重建 xterm 实例，避免长内容终端渐进重绘、短暂黑屏或必须调整窗口尺寸才恢复。
- **命令提示触发收紧**：终端输入 ghost 提示现在只在当前输入位于光标前且光标后没有已有内容时显示，避免在行中编辑时和后续文本重叠。
- **系统资源 CPU 百分比颜色修正**：CPU 卡片右上角和核心列表里的百分比文字改为与内存用量文字一致的灰色，避免同类指标颜色不统一。
- **系统资源面板标题色修正**：系统资源监控面板顶部标题和图标改为与卡片标题一致的绿色，避免标题区与下方模块颜色不统一。
- **Worktree 提醒 CLI 判断统一**：Worktree 并行隔离的“提醒”和自动隔离统一使用“已配置 CLI 工具”判断，任意自定义 CLI 都可触发，不再只依赖 Claude / Codex 类型识别。
- **终端粘贴权限优化**：终端右键粘贴、`Ctrl+V` 与 `Ctrl+Shift+V` 改用 Tauri 原生剪贴板读取，只申请文本读取权限，避免 WebView 剪贴板授权弹框拒绝后无法继续粘贴。
- **终端聚焦范围增强**：终端聚焦改为 All / 项目 / 目录分组 / Worktree 四类范围；项目右键新增“新建终端”，目录分组聚焦会包含其下 Worktree 终端，并通过隐藏保活与卸载快照避免切换聚焦窗口后对话历史丢失。
- **系统资源网络卡片布局微调**：收窄并压低网络卡片左侧上行/下载趋势图区域，右侧速率与今日累计流量区域获得更多空间，减少窄侧栏下的信息拥挤。
- **系统资源图表与磁盘卡片样式增强**：加深系统资源监控面板趋势图的面积阴影与折线发光效果，网络上行/下行趋势使用绿色/蓝色双配色，分区趋势图参考线改为实线/虚线/实线/虚线/实线样式；磁盘卡片取消读写折线，改为环形容量、用量明细、容量条和读写速率小块布局。
- **进程排行显示优化**：系统资源进程排行在软件列内展示对应图标，并优先显示进程对应的软件名称；无法识别软件名称时回退到命令，Windows 下会尽量读取 exe 版本信息和小图标，macOS/Linux 保持兼容并使用通用图标兜底。
- **系统资源监控重设计**：资源监控面板改为跟随当前侧边面板/终端主题强调色，不再固定绿色，并收敛卡片背景/边框的主色占比；系统卡移除 GPU、时区和采样行，IP 增加复制按钮；CPU 核心占用按面板宽度自适应排布。
- **系统资源 CPU 卡片收敛**：深色资源监控不再使用蓝色作为 CPU/网络等默认强调色，统一改为中性灰白 + 绿色/黄红语义色；CPU 趋势保留更长历史并加深面积阴影，核心列表默认折叠，可点击核心行展开查看。
- **CPU 核心展示调整**：CPU 核心项移除进度条，改为参考系统监控风格的多段竖条；占用越高会从绿色段递进到黄色段和红色段。
- **资源监控卡片增强**：内存环形图改细，网络上行/下载趋势按上下双向折线展示，磁盘改为合并所有磁盘并显示当前读写速度；进程排行固定前 5，按 CPU%、内存%、命令和 PID 四列展示；GPU 卡片改为监控仪表布局，展示当前负载、趋势、平均值、峰值和阈值状态。
- **资源监控设置**：设置 -> 侧边栏新增资源监控卡片显隐和排序，可像实时统计卡片一样调整系统、CPU、内存、网络、磁盘、GPU 和进程排行的展示顺序。
- **系统资源按卡片采集**：系统资源采集进一步绑定侧边栏资源卡片开关，关闭 CPU 卡片后不再为系统信息卡额外刷新 CPU，占用指示小猫也会停止独立 CPU 轮询。
- **系统资源磁盘卡片**：磁盘卡片不再显示具体盘符，合并容量后按总使用率调整环形图颜色，读写速度按当前速率变色，并新增类似网络卡片的读写速度双向折线趋势。
- **系统资源网络卡片**：网络卡片改为左侧双向趋势图、右侧当前上行/下载速率与今日累计流量；后端复用 `sysinfo` 网络计数并按本地日期维护轻量内存基线，不新增采样依赖。
- **系统资源监控性能优化**：资源监控后端改为按可见卡片采样，隐藏进程、磁盘、网络、GPU 卡片时不再触发对应高成本刷新；进程排行关闭 Linux task/thread 扫描并只为 Top 5 拼接命令，CPU 小猫在资源面板打开时暂停独立轮询，磁盘读写速度改为按实际采样间隔换算 `/s`。
- **系统资源内存展示**：内存卡片补齐可用、已用、缓存、空闲四项指标，并让四项都进入环形图；同时拉开环形图和指标文字间距，提升窄侧栏可读性。
- **系统资源模块标题色统一**：系统资源监控卡片标题行的图标和标题文字改为跟随侧边栏皮肤的语义绿色，经典终端皮肤下与黑白绿配色保持一致。
- **系统资源入口开关拆分**：设置 -> 侧边栏中的“系统资源监控”改名为“系统资源cat”，仅控制侧边栏下方 CPU 小猫显示隐藏；设置 -> 通用 -> 工具栏中的“系统资源监控”控制侧边栏系统资源按钮显示隐藏。
- **系统资源监控侧栏**：侧边栏新增可选系统资源监控，展示 IP、CPU 总占用与核心占用、GPU（可用时）、内存、网络上/下载速率、磁盘和高占用进程排行；面板关闭时不做全量采样，CPU 小猫开启后在固定栏底部随 CPU 负载加速。
- **系统资源侧栏视觉还原**：系统资源面板改为深色绿色监控仪表风格，补齐 CPU/网络趋势折线、核心分段柱、内存与磁盘环形图、进程排行表格，并扩大默认宽度以贴近原型布局。
- **系统资源侧栏窄宽度修复**：收敛内存、网络、磁盘和进程排行布局，避免 300px 左右宽度下卡片内容被裁剪、溢出或表格列互相挤压。

### 历史会话
- **会话画布节点文字裁切修复**：补足主链与工具分支节点的固定布局高度，避免标题、摘要和状态行在缩放或使用不同界面字体时被 Flex 纵向压缩、只显示部分字形。
- **历史文件变更记录修复**：会话详情“变更”页直接消费 Claude/Codex JSONL 解析出的结构化文件操作，支持还原 Codex 工具调用中的转义 Patch，并按操作时间列出真实文件路径和增删行数；文件使用与文件浏览器一致的 Material 图标，并通过彩色 Tag 区分新增、修改、删除，增加行与删除行分别使用绿色和红色；右键可跳转到产生修改的原文对话；Apply Patch 会先转换为标准 unified diff，再使用文件浏览器同款 `GitDiffViewer` 左右分栏对比。
- **列表与全文搜索索引化**：会话列表改为优先读取独立 SQLite 摘要缓存，后台仅增量解析新增或变化的 Claude/Codex JSONL；全文搜索改用 FTS5 trigram 索引并要求至少 3 个字符，首次建索引期间显示进度和部分结果，避免每次加载或搜索都全量扫描历史文件。
- **会话历史消息编辑**：历史会话详情的聊天气泡新增悬停操作栏，支持复制、编辑、删除单条消息和"在此后插入"新消息（可选用户/助手角色），修改直接写回 Claude / Codex 本地会话 JSONL，`--resume` 后 AI 基于修正后的记忆继续对话。编辑只替换文本内容并保留 uuid、usage、图片等原始字段；删除自动修复 Claude parentUuid 会话链；Codex 操作同步维护 `response_item` 与 `event_msg` 配对，保证模型上下文与 TUI 重放一致。工具调用等结构化消息不开放编辑，避免破坏协议配对。
- **消息批量删除**：详情页顶部新增"批量删除"选择模式，可勾选多条消息一次性删除；批量删除走单次原子写回，任一目标行校验失败整批拒绝，连续删除时 Claude 会话链会跨代上溯重链到幸存祖先，Codex 同步移除全部 `event_msg` 配对行。
- **编辑安全网与审计**：首次修改某会话文件前自动备份原文件到 `.cli-manager/history-backups/`；详情页新增「编辑记录」弹层，以字符级 diff 高亮（删除红色删除线、新增绿色底色，−/＋ 行符）展示每次编辑/删除/插入的前后差异，支持单条操作撤回——编辑可恢复修改前文本、插入可移除该消息、删除可就近恢复原消息（行号漂移由后端锚点扫描兜底），也可一键整体还原到编辑前的原始文件。写入采用文件指纹 + 行内容双守卫与原子替换，文件被外部改动时拒绝写入并自动重载会话；正在终端中运行的活跃会话编辑前会弹出警告确认；收藏会话编辑后快照自动同步。
- **画布缩放清晰度优化**：会话画布改为分离平移与布局级缩放，Ctrl+滚轮或缩放按钮放大后会按目标尺寸重新渲染节点文字、图标和连线，避免整块合成纹理被拉伸导致模糊。
- **继续对话继承项目启动参数**：从历史会话详情「继续对话」或列表右键「恢复会话」新开的内置终端，resume 命令会继承项目配置的 CLI 启动参数（如 `--permission-mode bypassPermissions` 跳过权限模式）与供应商切换参数（Claude `--settings` / Codex `--profile`）；仅当项目 CLI 工具与会话来源一致且未配置自定义启动命令（startup_cmd）时追加，环境变量与 Shell 的继承行为保持不变。
- **历史会话转换体验优化**：Claude / Codex 会话互转时跳过转换前的全量历史文件候选扫描，并在转换成功后把新会话直接插入当前列表再打开，避免列表清空重载造成卡顿。
- **Claude 转 Codex 会话恢复**：转换后的 Codex rollout 会补齐 `session_id`、`cli_version`、`source=cli`、`thread_source=user` 等 Codex resume 必需元数据，并按用户自定义 Codex 配置目录写入历史索引与 `state_5.sqlite`，避免 `No saved session found` 和 `does not start with session metadata`。
- **Codex 恢复后历史可见**：Claude 转 Codex 时同时写入模型上下文 `response_item` 与 TUI 重放所需的 `event_msg.user_message` / `event_msg.agent_message`，避免 resume 后模型知道上下文但控制台不显示旧对话。
- **Claude 历史导出兼容**：转为 Claude 会话时将 assistant 内容写成 Claude 期望的 content block 数组，避免 `message.content.map is not a function`。
- **历史会话来源筛选**：历史会话选择 Claude 或 Codex 且项目为“全部会话”时，后端会先按来源过滤再分页，避免第一页被其他来源占满后前端筛选为空。

### 文件浏览
- **文件拖拽路径复用 AI 路径格式**：从文件浏览器把文件/目录拖入终端时，插入的路径与右键“复制 AI 路径”一致，不再插入本地绝对路径；“复制 AI 路径”格式同步调整为不带项目名的 `@相对路径`（目录带尾 `/`，项目根目录为 `@`）。
- **文件拖入终端拖拽图标滞后**：从文件浏览器把文件/目录拖入内置终端时，跟随鼠标的拖拽预览图标不再滞留在右侧面板内、需拖到很左才出现。预览元素改用 Portal 渲染到 `document.body`，脱离带 `transform` 的侧边面板容器，使 `position: fixed` 正确以视口为基准跟随光标。
- **文件浏览器选中态看不清修复**：文件浏览器嵌在终端侧边面板深色底上，选中行原用应用主题的浅色选中背景与 `--primary` 文字色，与面板底色撞色导致文件名几乎不可读。选中态改为基于终端面板色系（青色半透明背景 + 面板前景亮色文字 + 左侧强调色条），保证选中文件名清晰可读。

### 项目配置
- **跨分组拖拽位置预选修复**：项目或分组拖到其他分组的已有节点时显示插入位置预选线，松手后按该预选位置排序，不再统一追加到目标分组末尾。
- **CLI 工具与启动命令二选一**：新建/编辑项目时，填写了 CLI 工具则显示“CLI 启动参数”并隐藏“启动命令”；CLI 工具为空则只显示“启动命令”。保存时自动清空被隐藏的字段，避免残留配置在运行时继续生效。
- **项目拖拽排序即时反馈**：项目或分组拖拽放手后立即更新列表位置，不再等待 SQLite 持久化和项目列表重新加载完成。
- **项目列表点击后滚动回顶部**：项目列表较长时，点击下方项目不再因聚焦树容器触发浏览器自动滚动到顶部。
- **项目树拖拽排序误选项目**：项目列表滚动后拖拽排序时，拖拽结束产生的点击不会再触发项目选择，避免误切到带“路径不存在”提示的项目。

### 同步
- **WebDAV 密码持久化到 Windows 凭据管理器**：修复保存密码后重启应用即丢失、需反复重输的问题。密码现保存到系统凭据管理器（不落明文配置文件），启动时自动恢复，设置页"已配置密码"状态与启动自动同步恢复正常。

### 修复
- **通用设置页卡死修复**：WSL 环境损坏或未正确安装时（部分 Win11 LTSC 机器常见），`wsl.exe`、`bun`/`bunx` 等探测子进程会挂起约 60 秒且无超时，进入设置 -> 通用触发的用量分析状态检测会连环阻塞数分钟形同卡死；现为全部探测调用加上超时（探测 10-15 秒、报告生成 180 秒、安装 600 秒），终端 Shell 扫描同时改为异步执行并对 WSL 探测限时 5 秒，不再阻塞主线程。
- **Codex 同步历史上下文启动修复**：从历史上下文启动 Codex 时改为按 PowerShell、cmd、fish 与 POSIX shell 分支生成注入命令，未显式传入 Shell 时在 Windows 默认按 PowerShell 处理，并传入原始上下文文本，避免 `developer_instructions` 被拆成 `starting` 等错误子命令。
- **图标依赖打包**：供应商图标改用 `@lobehub/icons` 深路径导入，避免打包时经由顶层入口拉入未安装的 `antd` peer 依赖导致构建失败。
- **中文输入法重复上屏**：内置终端现在会拦截 xterm `onData` 与 Windows IME 原生 `insertText` 兜底在极短时间内提交的同一段中文文本，避免输入“你好”变成“你你好好”，同时保留中文标点兜底输入。
- **终端 Tab 悬浮信息遮挡关闭按钮**：点击终端 Tab 关闭按钮时会先收起悬浮信息卡，避免浮层残留或遮挡导致无法关闭标签页。[#110](https://github.com/dark-hxx/CLI-Manager/issues/110)

## [V1.2.6] - 2026-07-07
### 设置
- **终端设置折叠与 Shell 管理**：终端设置页将终端行为、终端预览、终端主题库和终端背景改为折叠区块，并新增独立 Shell / 终端类型管理，可扫描当前平台可用终端、启用/禁用新建项目 Shell 下拉项，并支持添加名称 + 可执行文件路径的自定义终端。
- **安装包设置页样式修复**：补齐生产包 CSP 的运行时样式指令，恢复 Mantine 响应式样式与设置页内联样式注入，避免打包安装后终端主题卡片退化为单列、模型价格分段控件颜色丢失。
- **禁用硬件加速**：通用设置新增默认关闭的“禁用硬件加速”开关，开启后内置终端停用 WebGL，并在下次启动为 WebView2 添加禁用 GPU 参数，以降低核显/GPU 占用；说明中提示界面和终端重绘可能增加 CPU 开销。
- **设置导航图标**：设置弹窗左侧导航为通用、终端、快捷键、命令模板、供应商、模型价格、同步、Hook、命令提示、侧边栏和关于添加对应图标，并让图标跟随系统主题色，提升菜单识别度。
- **设置顶部栏布局**：关闭按钮固定在标题区右侧，与设置标题保持同一行；有搜索框的页面将搜索框放到下一行，避免顶部栏分裂。
- **开发者设置模块**：设置页新增“开发者”模块，集中管理 Windows 兼容修复、软连接兼容性、低内存模式、禁用硬件加速与调试模式；Windows 兼容修复仅在 Windows 显示，首次启动按系统 build 自动决定默认值，切换后提示重启应用。
- **开发者设置入口位置**：设置页左侧导航中的“开发者”入口调整到倒数第二，保留“关于”作为最后一项。
- **更新后设置保留修复**：统一设置、会话、同步和外部会话同步记录的持久化路径到 `.cli-manager` 数据目录，并在启动迁移旧 Tauri 数据目录时只补缺失项、不覆盖已有用户值；设置写入改为立即落盘，终端辅助面板宽度也改由 `settings.json` 保存，降低更新或重启后恢复默认值的风险。

### 终端

- **Codex Windows 滚动条修复**：Windows 内置终端随包侧载新版 Windows Terminal `conpty.dll` 与 `OpenConsole.exe`，让 `portable-pty` 优先使用新版 ConPTY/OpenConsole，缓解旧 Windows build 下 Codex 清屏重绘后 scrollback/滚动条不增长的问题。
- **命令提示路径补全**：终端输入提示新增路径候选源，支持 `cd D:/work/`、`ls src/` 等目录/文件后缀预测；会结合 `cd` 提交结果与 shell integration cwd 序列维护当前目录，并补强基于上一条命令的历史候选排序。
- **终端操作栏精简**：移除右侧终端操作栏的字体缩小、重置、放大按钮，避免占用侧栏空间；终端字号仍可通过设置页和 `Ctrl + 滚轮` 调整。
- **LLM 命令提示调试日志**：命令提示的大模型可用性检测与二阶段推测现在跟随系统“调试模式”写入本地日志文件，记录端点类型、脱敏端点、模型、耗时、HTTP 状态、前端安全拒绝/回退原因和 Token 用量，不记录 API Key、完整输入、prompt、history 内容或响应正文。
- **命令提示存储管理**：命令历史不再记录明显不是 shell 命令的自然语言输入，避免中文等无效指令污染候选；命令提示设置页暂时隐藏未成熟的 LLM 推测配置，并新增已存指令数、估算占用空间和清理存储按钮。
- **Windows 外部文件拖拽恢复**：重新启用 Tauri 主窗口原生文件拖放事件，恢复从系统文件管理器拖拽文件到内置终端时插入本地路径的能力。
- **供应商缺失提示优化**：项目绑定的 cc-switch 供应商被删除后，创建终端失败不再直接显示 `provider_not_found`，改为提示用户重新选择供应商或恢复跟随全局。
- **项目树供应商徽章精简**：项目级供应商徽章改为显示更短的供应商/模型代号，完整名称保留在悬浮提示中，减少项目名右侧文字占用。
- **终端输入提示接入 LLM 二阶段推测**：输入提示在本地历史、命令模板和内置 AI CLI 命令库之外，新增可选 OpenAI 兼容 LLM 推测；本地建议先快速显示，输入稳定后再异步请求模型提升候选，失败、超时、不可用、过慢或返回不安全候选时保留本地建议。发送给模型的历史/模板上下文会按当前命令根过滤并脱敏，AI 后缀会拒绝危险管道与强制执行参数；后端复用 HTTP client 并限制模型响应体大小，前端统计改为防抖批量写入。设置侧栏在 Hook 下方新增独立“命令提示”页，可维护 Base URL、API Key、模型、内置/自定义提示词、快速可用性检测与请求成功率、耗时、Token、回退、采纳统计；Base URL 可填写根地址、`/v1`、`/v1/chat/completions` 或 `/v1/responses`，后端会自动识别接口。
- **终端分屏与侧栏操作优化**：分屏 Pane 尺寸变化、Pane 放大/还原、终端侧栏打开与宽度变化加入轻量过渡；拖拽分隔条或侧栏宽度时禁用过渡以保持跟手。
- **终端粘贴权限优化**：终端右键粘贴、`Ctrl+V` 与 `Ctrl+Shift+V` 改用 Tauri 原生剪贴板读取，只申请文本读取权限，避免 WebView 剪贴板授权弹框拒绝后无法继续粘贴。
- **搜狗输入法兼容性修复**：内置终端不再在捕获阶段阻断 xterm 的 IME 事件链，中文单字上屏更稳定，并避免用空格确认候选后在末尾残留多余空格。

### 历史会话与 AI Replay

- **AI Replay 快照瘦身**：代码快照 Diff 改为写入 `.cli-manager/replay-snapshots/` 文件，SQLite 只保存快照文件引用和元数据；每个应用版本首次启动会自动检查并迁移旧内联快照，清理 DB 中的大型 `payload.patch` 字段，保留查看 Diff、回滚与 Fork 能力。

### 修复

- **恢复全局供应商徽章残留**：项目或 Worktree 从项目级供应商恢复为跟随全局时，会同步清理旧 Claude settings 覆盖、刷新实时项目快照并防止旧的徽章探测结果回写，避免侧栏继续显示已移除的供应商徽章。
- **WSL 软连接项目路径选择与校验**：通用设置新增默认关闭的“软连接兼容性”开关，开启后新建项目路径旁才显示小号 WSL 入口，选择器只展示被 Windows 原生弹窗过滤的 WSL 目录软连接；校验 `\\wsl.localhost\...` / `\\wsl$\...` 路径时改用 WSL 内部 `test -e`，文件浏览根路径枚举也会跟随命令行软连接目录。
- **WSL 软连接 Git 状态修复**：当 WSL UNC 项目实际软连接到 `/mnt/<盘符>/...` 的 Windows 工作区时，Git 变更查询会解析真实路径并回退到 Windows/native Git 状态，避免 WSL Git 因换行/索引差异把所有文件误判为修改。
- **WSL Git 变更识别**：WSL UNC 项目的 Git 状态查询改为对当前仓库临时设置 `safe.directory`，避免仓库所有权校验失败时误显示“无文件变更”。
- **WSL Git 操作兼容修复**：查看 WSL UNC 项目的文件 diff、暂存/取消暂存、提交、推拉、分支切换等 Git 操作统一复用 WSL 兼容仓库打开和 `wsl.exe git` 执行路径，避免 libgit2 Owner 校验或 Windows git 访问 UNC 路径失败。
- **项目加载失败提示**：项目树加载失败时不再把 SQLite/Tauri 原始英文错误直接显示到界面，改为展示可读提示并把详细异常写入日志。
- **终端侧栏弹窗配色**：命令模板与历史命令弹窗现在跟随终端右侧操作栏皮肤配色，避免浅色应用主题下弹窗与侧栏割裂，并去除边框发光效果。
- **命令提示补全快捷键**：终端输入提示出现 ghost 后缀时，除 `Tab` / `Ctrl+Space` 外，现在也可用方向键右键采纳补全；无候选时右键仍交给 shell/CLI 正常处理。
- **开发启动 Tailwind 扫描异常**：限制 Tailwind 4 自动扫描范围到前端源码目录，避免调试文档中的 Windows 历史路径被误识别为 CSS 变量转义并触发 `Invalid code point`。
- **WSL 软连接路径校验**：项目路径健康检查兼容 WSL 软连接节点，`\\wsl.localhost\...` / `\\wsl$\...` 路径会在 WSL 内同时按存在路径和软连接本身判断，避免软连接项目误报“路径不存在”。
- **项目加载失败迁移修复**：启动加载项目列表前会预检并修复已知 SQLite migration 13-15 分支编号漂移，将 `cli_args`、Worktree 隔离表和历史收藏快照的迁移记录对齐到当前版本，避免出现 `migration 13 was previously applied but has been modified` 后项目树加载失败。
- **系统通知滚动条修复**：Hook 系统通知正文改为短格式并截断过长详情，应用内 Hook toast 取消外层滚动裁剪，避免内容不需要滚动时仍显示滚动条。
- **前台 Hook 系统通知降噪**：Hook 设置新增“窗口聚焦时不发送系统通知”开关，默认开启；CLI-Manager 主窗口已聚焦时仅保留应用内 Hook toast，关闭该开关后即使窗口聚焦也会按原设置发送系统通知。
- **历史会话来源筛选**：历史会话选择 Claude 或 Codex 且项目为“全部会话”时，后端会先按来源过滤再分页，避免第一页被其他来源占满后前端筛选为空。
- **项目列表点击后滚动回顶部**：项目列表较长时，点击下方项目不再因聚焦树容器触发浏览器自动滚动到顶部。
- **项目树拖拽排序误选项目**：项目列表滚动后拖拽排序时，拖拽结束产生的点击不会再触发项目选择，避免误切到带“路径不存在”提示的项目。
- **中文输入法重复上屏**：内置终端现在会拦截 xterm `onData` 与 Windows IME 原生 `insertText` 兜底在极短时间内提交的同一段中文文本，避免输入“你好”变成“你你好好”，同时保留中文标点兜底输入。
- **终端 Tab 悬浮信息遮挡关闭按钮**：点击终端 Tab 关闭按钮时会先收起悬浮信息卡，避免浮层残留或遮挡导致无法关闭标签页。[#110](https://github.com/dark-hxx/CLI-Manager/issues/110)


### 历史用量分析

- **项目筛选同步自定义项目列表**：历史用量分析的项目筛选改为使用左侧维护的自定义项目/分组列表，并按项目路径过滤 Claude / Codex 历史统计，不再直接展示历史日志里的 raw `project_key` 列表。
- **模型价格区分推理强度**：识别本地模型、历史统计和今日项目用量会对裸 GPT 版本模型保留 `模型名(reasoning effort)` 后缀，例如 `gpt-5.4(high)`、`gpt-5.6(xhigh)`；`gpt-5.3-codex-spark` 这类带用途后缀的模型不会误生成 `high` 变体。未配置对应变体价格时计入未定价 Token，不再套用基础模型价格。
- **模型价格同步范围优化**：模型价格设置页新增“同步缺失价格”和“同步当前范围”，当前范围会尊重筛选与搜索条件；远程只有基础模型价格时，reasoning effort 变体只进入候选确认，不自动套价。
- **今日项目用量明细**：实时统计和历史详情侧栏的“今日项目用量”卡片新增输入、输出、缓存命中、缓存写入与未计价 Token 明细，便于核对总 Token 与费用估算差异。



### 安全加固

- 收紧项目文件写入/复制、transcript 显式路径、WSL 历史扫描、Markdown 外链、历史图片渲染、WebDAV 密码存储、背景图导入、同步导入、Tauri capability 与 CSP 边界。
- 改进非 Windows PTY 关闭时的进程组清理，并避免外部终端日志打印完整启动命令。

### Git Worktree

- **并行任务隔离**：项目支持 Git Worktree 隔离策略；默认改为“不提醒”，普通打开行为不再主动弹出 worktree 提示；也可选择“提醒”、并行时自动隔离或始终自动隔离，项目已配置 CLI 工具且已有同项目终端时可提示或自动创建独立 worktree，`always` 策略则对本地 Git 项目每次打开都创建，并在新终端中使用隔离目录和 `wt/<任务名>` 分支。
- **Worktree 右键菜单补齐项目操作**：项目树中的 Worktree 右键菜单新增「浏览文件」和「切换供应商」，文件浏览会进入对应 Worktree 目录；供应商覆盖按主项目和单个 Worktree 独立保存，徽章只显示在对应行，避免主仓库切换串到 WT 行；终端 Tab 的 Worktree 徽章菜单保持精简，不新增这两个入口。
- **Worktree 依赖检测提示开关**：项目 Worktree 设置新增“开启 Worktree 后检测依赖安装”勾选框，默认关闭；只有勾选后，新建或打开 worktree 时才会自动检测依赖并弹出安装提示，右键菜单中的“安装依赖”仍可手动检测和打开安装 Tab。
- **Worktree 可见与管理**：项目树显示 worktree 子项，终端 Tab 显示 worktree 徽标；右键菜单支持打开目录、安装依赖、完成任务和丢弃 worktree。
- **Worktree 历史入口**：项目树和终端 Tab 的 Worktree 右键菜单新增“会话历史”，项目筛选仍归属主仓库项目，实际历史查询限定在 Worktree 独立目录；历史列表中的 Worktree 会话会显示 `WT` 标记，便于和主仓库会话区分。
- **完成任务向导**：Worktree 支持提交全部改动、合并回主工作区和清理目录/分支；主工作区脏时拒绝合并，冲突时自动中止合并并列出冲突文件。
- **Worktree 上下文隔离修复**：切换到 Worktree 终端 Tab 时，右侧实时统计、Git 分支查询和文件面板会使用 Worktree 目录；已绑定 CLI sessionId 的实时统计不再回退到同项目其他会话，避免串显主仓库或邻近 Tab 数据。
- **Worktree 完成流程 no-diff 保护**：完成任务时若 Worktree 分支与主工作区没有内容差异，会阻止无意义合并并提示无需合并；Worktree 无未提交改动时可直接进入合并/清理阶段，不再要求输入提交信息。
- **Worktree 安装依赖入口修复**：项目树中对 worktree 执行“安装依赖”时，会直接打开对应 worktree 的终端页签执行安装命令；若无需安装则给出提示，不再只停留在依赖检测流程。
- **项目树 Worktree 列表折叠**：包含 worktree 的项目行支持展开/收起子列表，键盘左右方向键也会按树控件习惯展开、收起或进入子项。
- **Worktree 图标优化**：将原本复杂的文件夹式 SVG 替换为更适合 16px 显示的线性 worktree 分支图标，并同步项目树浮层、拖拽预览和终端 Tab 徽标。
- **浅色主题 Worktree 导线修复**：浅色主题下 Worktree 子列表缩进导线改为低对比边界色，和深色主题保持一致，避免出现过亮的绿色竖线。
- **Worktree Tab 徽章菜单主题适配**：点击终端 Tab 中的 Worktree 徽章时，弹出的操作菜单会复用终端 Tab 右键菜单的终端主题色，避免浅色应用主题下覆盖深色终端区域。
- **Worktree Tab 与项目树联动**：切换到 Worktree 终端 Tab 时，左侧项目树会自动展开并选中对应 Worktree；点击已打开的 Worktree 子项会切回对应终端 Tab。
- **Worktree 完成任务提示优化**：主工作区脏时不再显示 `dirty_main_worktree` 裸错误码，合并冲突时明确提示已自动 `merge --abort`，并展示冲突文件和下一步处理建议。
- **Worktree 丢弃权限失败修复**：丢弃 worktree 前会先关闭关联终端页签，后端对 Windows 文件锁导致的 `Permission denied` / `failed to delete` / `os error 32` 做有限重试；Git 已登记但需要按 stale 清理的目录也会重试删除，降低“另一个程序正在使用此文件”导致的丢弃失败概率。
- **Worktree 损坏目录丢弃修复**：当 Git 仍登记了 worktree 的 path/branch，但目录内 `.git` 已缺失或 Git 返回 `is not a working tree` 时，丢弃流程会按已登记 stale worktree 清理目录、执行 `worktree prune` 并删除对应 `wt/` 分支。

### Git 变更

- **分支工作流增强**：Git 变更面板当前分支区域新增分支菜单，支持查看本地/远程分支、搜索分支、切换本地分支、从远程分支 checkout 并建立跟踪分支、从当前 HEAD 新建并切换分支，以及执行安全 `fetch --prune` 刷新远端信息；checkout 遇到本地改动会被覆盖时不会强制切换，会提示先提交或暂存。分支菜单输入状态已从主面板渲染中隔离，长分支列表按前 80 条渲染并提示继续搜索，降低输入和滚动卡顿。
- **Smart Checkout**：切换分支会覆盖本地未提交改动时，Git 面板会弹出确认框；用户确认后执行 `stash push -u`、切换分支、再 `stash apply`，不使用强制 checkout，且保留 stash 记录作为兜底恢复点。若 apply 发生冲突，会提示用户解决冲突并刷新 Git 面板状态；该场景不再误显示 pull/merge 的“中止”入口。
- **未跟踪文件删除**：Git 变更面板的未跟踪文件和未跟踪目录右键菜单新增“删除”操作，删除前会二次确认；后端会重新校验路径仍为仓库内未跟踪文件，只删除对应未跟踪文件并刷新面板，避免误触“丢弃全部已跟踪改动”。
- **Git Diff 弹窗层级修复**：Git 变更面板中的 Diff 窗口改为挂载到全局 Portal，恢复独立弹框体验，避免被右侧工具栏宽度和裁剪限制，用户可完整查看并执行回滚操作。

## [V1.2.5] - 2026-07-04

### 历史会话与 AI Replay

- **历史会话 sessionId 搜索**：历史会话全局搜索现在会直接匹配 Claude / Codex 的 `sessionId`，粘贴会话 ID 可定位并打开对应历史会话。
- **AI Replay 时间轴样式调整**：移除时间轴顶部搜索框，并修正时间轴竖线与事件图标圆心的对齐。
- **AI Replay 长消息收敛**：时间轴列表中的长事件摘要改为简略显示，避免 traceback 等大段内容撑高列表项；完整内容仍可在详情区查看。
- **历史会话元数据编辑优化**：会话别名、标签与保存操作调整到同一行，保存按钮文案简化为“保存”，标签输入支持从已有标签中选择或继续手动输入。
- **Codex / Claude 历史项目同步**：首次启动且尚未维护项目时，会延迟扫描本机 Claude / Codex 历史项目，并通过同步弹窗让用户选择要纳入左侧项目列表的历史项目；已维护项目列表时启动不再自动扫描或提示，后续手动检测合并到历史会话列表的刷新按钮中，刷新时仅对缺失的历史项目弹出同步提示，并避免重复导入 CLI-Manager 自己生成的同步中间会话。
- **同步历史终端**：左侧项目列表可展示同步来的历史分组，并能打开聚合后的只读上下文终端；终端会先写入历史聚合上下文，再发送对应 `claude` / `codex` resume 命令，避免上下文输出和启动命令抢写。
- **来源筛选样式修复**：历史会话列表顶部的 Claude / Codex / 全部来源切换恢复为 V1.2.4 风格的分段控件，并为中间的 Claude 留出更宽列；收藏过滤移到下方操作区，避免顶栏拥挤时标签被挤成竖排、省略或与刷新按钮重叠。
- **会话树图标降噪**：历史会话列表的展开/收起、关闭和 Subagent 标识改为更轻量的线性图标；展开/收起与关闭操作使用裸图标样式，降低列表视觉噪声。
- **收藏过滤**：历史会话侧栏新增“只看收藏”过滤按钮；开启后会话列表只显示已收藏会话，全局搜索结果也只展示收藏会话命中；历史会话列表每批加载数量从 100 条调整为 20 条。
- **图片标题显示优化**：历史会话列表中，首条消息为图片时不再直接显示 `[Image #1]`，单图显示为 `[图片]`，多图显示为 `[图片1][图片2]`，并继续拼接该会话消息中的剩余文字；修复带 `</image>` 闭合行、同一行闭合标签和重复 `[Image #1]` 前缀时标题被截成 `[图片] </image>` 的问题；同步提升历史索引缓存版本，避免旧缓存继续只显示图片占位。
- **会话列表图标简化**：历史会话列表内的展开、关闭和 Subagent 标识改为低饱和轻量图标，减少列表视觉噪声。
- **会话列表滚动错位修复**：历史会话侧栏虚拟列表改为按真实行高测量，避免滚动后会话卡片、子会话树线和行间距重叠变形。
- **原文图片展示**：历史会话原文中的本地图片标记会优先以内联缩略图展示，点击可放大预览，预览中按 Esc 会优先关闭图片，并保留图片标记后的正文；图片文件不存在、格式不支持或读取失败时保留原始标记文本。
- **会话列表信息降噪**：历史会话列表改为来源图标 + 标题 + 时间/消息数的紧凑结构，移除可见的来源/项目长文本，删除按钮也改为弱化显示以跟随系统主题。
- **原文对话模式**：历史会话「原文」页签改为聊天气泡展示，通过方形圆角用户/AI 头像和不同气泡配色区分消息来源；气泡上方显示消息时间和可用的 in / out / cache Token，长消息默认省略预览，可展开查看全文，并使用当前主题变量适配浅色/深色主题。
- **原文气泡元信息修复**：Codex `response_item` 消息会继承外层时间，独立 `token_count` 事件会回填到最近的 AI 气泡，避免气泡上方不显示时间和 Token。
- **原文展开按钮降噪**：历史会话长消息的“展开全文 / 收起全文”改为气泡内轻量文字操作，减少按钮底色和图标块存在感。
- **收藏会话持久化**：历史会话点击收藏时会把完整会话快照保存到本地 SQLite；原始 Claude/Codex 历史文件被清理后，已收藏会话仍可从收藏快照中只读打开。Refs #90
- **历史会话入口图标简化**：历史会话工具栏和项目菜单入口改为更直观的回转时钟图标，降低原复杂图标的识别成本。

### 终端、分屏与主题

- **终端输入提示**：内置终端新增类似 fish autosuggestions 的内联 ghost 提示，基于本地命令历史和命令模板推测当前输入后缀；有候选时 `Tab` / `Ctrl+Space` 只补全后缀、不自动执行，无候选时 `Tab` 继续交给 shell/CLI，并预留 `gpt-5.3-codex-spark` AI provider 接口但当前不发起模型请求。
- **孤儿 PTY 进程清理**：前端会低频上报当前仍存在的终端会话 ID，后端按 `PtyManager` 持有的 sessionId 对账；对缺失会话先标记并等待宽限期，只清理确认失联的 PTY 根进程树，避免按 
ode.exe`、`bash.exe` 等进程名误杀外部任务。
- **分屏终端底部空白修复**：终端分屏尺寸变化后会在 xterm fit 完成时刷新当前视口，避免下方区域残留空白且不继续输出内容。
- **中文字符宽度修复**：内置终端接入 xterm Unicode 11 宽字符表，改善中文、Emoji 等宽字符在 Claude / Codex TUI 中的对齐和显示问题。
- **终端分屏项目选择样式修复**：右键分屏选择终端时，项目列表默认态改为透明背景，仅在悬浮或聚焦时高亮，避免整列项目呈现灰色块。
- **终端主题独立性修复**：终端主题改为始终使用独立设置，切换通用设置中的系统/浅色/深色应用主题时不再自动改变终端主题；旧的“跟随应用”配置会在加载时迁移为当前具体终端主题。
- **终端主题库显示修复**：设置页终端主题库恢复显示全部内置终端主题，不再按当前应用明暗主题隐藏另一组主题。
- **终端 Tab 栏主题独立性修复**：浅色终端主题下，Tab 栏配色改为跟随终端主题自身，不再被系统或应用深色主题切换影响。
- **浅色终端 Tab 栏样式优化**：浅色皮肤下终端 Tab 栏改为暖白背景，选中 Tab 使用白底与加深边框，未选中 Tab 降低灰度对比，避免重灰标签栏割裂终端区域。
- **浅色终端空状态对比度修复**：浅色终端主题下，“无活跃终端”标题改为黑色，说明文字改为灰色，终端图标块改为深色底，避免继续呈现浅白图标块。
- **命令历史弹窗透明度修复**：命令历史弹窗背景调整为 99% 不透明，减少与终端背景重叠导致的可读性问题。
- **终端工具侧栏皮肤修复**：终端右侧工具窄栏的背景、边线和按钮功能色改为跟随“侧边面板皮肤”，不再被系统浅色主题覆盖。
- **终端侧边栏浅色按钮恢复**：修复合并后浅色主题终端侧边栏按钮被固定灰色覆盖的问题，恢复按钮图标按功能色区分、悬浮和选中态跟随终端面板主题。
- **终端工具栏图标颜色区分**：浅色主题下历史命令、全屏、历史会话三个相邻入口改为青色、蓝色、琥珀色，避免全部偏蓝导致识别冲突。
- **终端命令弹框背景统一**：命令模板与命令历史弹框改为跟随当前终端主题面板底色，并同步提亮正文/次级文字对比度，去除原先与终端区脱节的浅色/玻璃背景，提升深色终端下的连续性与可读性。
- **子任务 transcript 分屏主题适配**：Claude / Codex 子任务自动分屏打开的 transcript 面板改为跟随当前终端主题；仅调整子任务 transcript 专用链路，浅色终端下消息卡片、Markdown 文本与代码块不再固定深色配色，其他 Markdown 使用点保持原有行为不变。
- **外部文件拖拽路径显示**：启用 Tauri 原生文件拖放事件，从系统文件管理器拖拽文件到内置终端时会插入按当前 Shell 引号规则格式化后的本地路径。
- **终端标签选中态跟随主题**：终端标签悬浮和选中背景改为基于当前终端主题背景的纯色加深状态，边框沿用同色系弱边线，不再呈现固定偏亮色块或浅色渐变阴影。
- **终端侧边面板互斥开关**：设置 -> 侧边栏新增“一次只打开一个终端侧边面板”开关，默认开启；打开历史会话、实时统计、Git 变更、Replay 或文件面板时会自动收起其它终端侧边面板，关闭后非合并模式保留多面板并排行为。

### 实时统计

- **实时统计最新变更 Diff 显示优化**：Codex apply-patch 等无法解析为标准 unified diff 的内容，现在会使用项目现有 Monaco 编辑器只读展示，避免回退成普通文本块。
- **实时统计 Token 趋势填充色修复**：Token 趋势折线按模型切换颜色时，下方面积填充同步使用对应线段颜色，避免填充色与折线色不一致。
- **实时统计终端主题配色修复**：终端侧边面板背景继续跟随终端主题，但实时统计文字与图表功能色改为独立语义色，避免 Forest Night 等终端配色把面板整体染成单色。
- **实时统计最新变更配色优化**：最新变更卡片中的新增行数统一使用绿色、删除行数统一使用红色，文件列表内的 `+/-` 文本也同步按颜色区分，提升扫读辨识度。
- **实时统计模型上下文刷新修复**：同一 CLI 会话中切换模型后，“模型与上下文”卡片会显示最新模型，并按最新上下文上限、当前上下文和思考强度计算剩余空间，不再停留在旧模型数据。
- **实时统计 Token 趋势模型区分**：Token 趋势保持单条连续折线，并按请求归属模型切换线段颜色；悬浮提示会显示该点模型名称。
- **实时统计最新变更对比统一**：实时统计“最新变更”的查看对比改用 Git 变更同款 Diff 窗口，并兼容 Codex Patch 文本兜底显示。

### 文件浏览器

- **文件浏览器折叠层级修复**：自动折叠聚合行现在会在子目录层级继续生效，不再只处理文件树最外层目录。
- **WSL 文件浏览修复**：文件浏览器打开 `\\wsl.localhost\...` 或 `\\wsl$\...` 项目时，目录列表改由 WSL 内部枚举，避免 Windows 原生 `canonicalize` 导致 `path_canonicalize_failed`。
- **文件树刷新展开状态修复**：手动点击文件浏览器刷新时会保留并刷新当前已展开目录，不再出现目录内容折叠但箭头仍显示展开、下次需要点击两次才能展开的问题。
- **文件浏览器自动刷新精确化**：文件 watcher 事件现在会携带变更路径，前端按受影响目录刷新，并串行合并连续刷新，降低 Codex 批量改文件后的重复 IO 和刷新乱序风险。
- **文件浏览器自动刷新性能优化**：文件 watcher 事件会在前端合并后再刷新，并在后端忽略 
ode_modules`、`target`、`dist`、`.gitnexus` 等高噪音目录，减少频繁保存或构建时的无效刷新。
- **文件浏览器自动刷新**：项目文件浏览器改为监听项目目录变化；在终端或外部工具修改并保存文件后，文件树、Git 状态点和未脏的已打开文件预览会自动刷新，无需再手动点击刷新。watcher 不可用时会降级为低频轮询，未保存文件不会被自动覆盖。
- **文件浏览器 Git 状态标记**：文件树和文件搜索结果会用不同颜色标记已修改、新增、删除、重命名、冲突和未跟踪文件；打开有变更的文本文件时，编辑器左侧与概览标尺会显示新增、修改、删除位置，便于直接定位改动。
- **文件浏览器内嵌 Diff**：有 Git 变更的文件可通过右键菜单在文件编辑器 Tab 中打开 Diff，并支持文件、代码块和选中行回滚；内嵌 Diff 会跟随当前终端主题背景。
- **文件浏览器搜索与菜单主题统一**：文件浏览器搜索框改为更紧凑的内嵌模式切换，右键菜单改为继承文件面板主题变量，避免深色侧边栏下出现浅色割裂。
- **文件浏览器右键打开所在文件夹**：文件树、文件/代码搜索结果和根空白区域右键菜单新增“打开所在文件夹”，文件项会在系统文件管理器中选中目标文件；文件浏览器顶部项支持双击打开项目位置。

### Git 变更

- **Git 面板子仓库扫描启动修复**：补注册后端 `git_list_repositories` 命令，避免启动后前端枚举项目 Git 仓库时调用失败，并消除对应 Rust 未使用警告。
- **Git 变更右键打开源文件**：Git 变更文件列表右键菜单新增“打开源文件”，可直接在文件编辑器 Pane 中打开对应源文件；删除状态文件会禁用该入口。文件编辑器页激活时，右侧 Git 面板也会关联到该文件所属项目。
- **Git 面板多子仓库监控**：项目根目录下存在多个 git 仓库（主仓库 + 嵌套子仓库，或纯文件夹 + 多个仓库）时，Git 面板顶部新增仓库切换下拉，可切换到任意子仓库查看变更、暂存、提交、推拉；扫描限深并排除 
ode_modules` 等大目录，单仓库项目 UI 保持不变；子仓库内文件改动同样触发面板自动刷新。[#85](https://github.com/dark-hxx/CLI-Manager/issues/85)
- **嵌套 git 子仓库扫描兼容**：主仓库下存在嵌套 git 子仓库时，变更列表不再把子仓库目录当作未跟踪文件展示，点击未跟踪条目也不会再出现"读取文件失败：文件名、目录名或卷标语法不正确 (os error 123)"等原始系统错误；目录条目改为返回友好提示。[#85](https://github.com/dark-hxx/CLI-Manager/issues/85)
- **Git Diff 弹窗 Esc 关闭**：文件 Diff 弹窗支持按 Esc 键关闭，与其它弹窗交互习惯一致。

### 项目、供应商与命令模板

- **浅色项目树样式恢复**：修复合并后浅色主题项目行被统一灰色胶囊背景覆盖的问题，未选中项目恢复原有轻量背景，仅悬浮时显示强调底色。
- **项目列表右键菜单加深**：项目/分组右键菜单背景改为更实的面板色；深色模式下压低边框与阴影亮度，降低透明感和边缘发光导致的可读性问题。
- **CLI 启动参数配置**：项目维护弹窗在「CLI 工具」下新增「CLI 启动参数」输入框（如 `--permission-mode bypassPermissions`），整串透传拼接到 CLI 工具后；与项目级供应商切换兼容，`--profile` / `--settings` 仍自动追加且用户手写时不重复；`startup_cmd` 非空时行为保持不变（整条覆盖，CLI 启动参数不参与）。[#84](https://github.com/dark-hxx/CLI-Manager/issues/84)
- **cc-switch WSL 数据库读取修复**：供应商设置读取 `\\wsl.localhost\...` 下的 `cc-switch.db` 时改用只读免锁连接，避免 WSL SQLite 文件锁导致“database is locked”。
- **供应商模型测试增强**：切换供应商弹窗新增单个供应商模型测试与测试全部能力，会按当前 CLI 类型真实读取 cc-switch 配置并测试校验模型是否可用，测试中展示行内状态与批量进度，结束后汇总正常、较慢和失败数量。
- **命令模板列表样式修复**：设置页命令模板列表改为卡片式列表展示名称、作用域与命令，并将新建入口调整为主题色按钮样式。
- **侧边栏命令模板面板优化**：终端侧边栏命令模板弹窗改为紧凑工具面板，新增搜索、作用域筛选、模板数量、运行/编辑/删除快捷操作，支持弹窗内编辑模板，并在删除前提供确认提示。

### Hook 与通知

- **cc-switch Hook 保护 WSL 锁库修复**：Hook 通用配置保护状态检查改为只读连接读取 cc-switch 数据库，并为同步写入增加锁等待，避免选择 `\\wsl.localhost\...` 下的 `cc-switch.db` 时误报 `database is locked`。
- **Claude Code 工具生命周期降噪**：`ToolStart` / `ToolStop` 仅保留内部事件记录，不再触发应用内 Hook 弹框，避免普通工具调用开始/结束频繁打扰。
- **Hook 弹框样式统一**：应用内 Hook 弹框改为右下角轻量白底通知样式，并按完成、失败、审批、注意等含义显示不同图标。

### 稳定性、性能与诊断

- **启动与渲染失败兜底**：新增启动失败页与全局渲染错误边界，应用初始化或界面渲染异常时会展示可复制的错误详情，不再直接白屏。
- **调试日志降噪**：WebView 普通诊断日志改为跟随“调试模式”输出，关闭调试模式时减少控制台噪声；真实错误仍保留上报。
- **控制台日志跟随调试模式**：WebView 侧 `oom-diagnostics:webview`、Git 轮询、文件监听降级和系统字体读取等普通 `console.log/info/warn` 输出现在只会在“调试模式”开启时打印，关闭调试模式时不再污染控制台；真实错误上报保持不变。
- **子任务转录渲染提速**：子 Agent 自动分屏的转录面板改为增量解析（仅解析新增内容，内容重置或前部裁剪时才全量重解析），消息行与共享 Markdown 组件加入渲染缓存，单面板最多渲染最近 300 条消息并在顶部提示省略数量；面板不可见（切走 Tab、布局隐藏）时暂停内容订阅与解析，切回后一次性追平。修复子任务转录持续增长时主终端打字与 Tab 切换卡顿的问题。
- **退出进度反馈与提速**：确认退出后立即显示全屏进度遮罩（"正在同步数据…"/"正在关闭终端会话…"），不再出现数秒无响应；关闭期自动同步限时 8 秒，超时、冲突或失败会在遮罩内短暂提示后继续退出并记录日志；Windows 退出时改为单次批量终止全部终端进程树，多终端场景退出时间显著缩短。
- **常驻组件订阅收窄**：命令模板面板、命令历史面板与同步状态指示器改为按需订阅所需状态字段，避免终端高频状态变化（如子任务转录追加）触发无关重渲染。
- **低内存模式**：设置 -> 通用新增「低内存模式」开关；开启后后台终端隐藏超过 10 秒会释放 WebGL/GPU 渲染资源，切回时只重建渲染层并刷新当前视口，不会重启终端、断开 PTY 或丢失 scrollback。

### macOS 兼容性与可访问性

- **Codex 手动输入回车修复**：移除内置终端对手动 direct `codex` 回车的特殊重发/清屏覆盖，Windows、Linux 与 macOS 统一直接提交用户已输入的原始命令，修复输入 `codex` 后可能被重复拼接成 `codexcodex` 的问题。
- **macOS 新增终端 Shell 默认值修复**：左侧 Projects -> New 的“新增终端”弹窗在 macOS 下会默认回填 `zsh`，不再停留在“请选择”；保留原有自定义下拉样式，并补充 `INFO/WARN/ERROR` 级别日志用于继续排查 Shell 预填链路。
- **新增终端弹窗可访问性修复**：补齐“CLI 工具 / Shell”控件的稳定可访问名称、首焦点与关闭后焦点回收；`CLI 工具` 输入框支持更稳定的键盘展开/收起与方向键导航，按 `Esc` 时会优先收起下拉，不再误关闭整个“新增终端”弹窗；占位提示同步改为明确支持自定义输入。

### 文档

- **README Star 增长折线图**：README 中文/英文版本新增 Star History 实时折线图，支持浅色/深色 GitHub 主题自动切换，方便查看项目 Star 增长趋势。

## [V1.2.4] - 2026-07-01
### 设置与更新

- **自动更新入口跳转修复**：启动后自动更新提示中的“查看更新”按钮现在会直接打开“设置 -> 关于”，不再误跳到“设置 -> 通用”。

### 供应商切换与数据目录

- **项目级配置文件启动**：Claude 供应商切换改为生成 CLI-Manager 独立 settings 文件，并在内部终端启动时追加 `claude --settings <file>`；Codex 继续生成独立 profile，并通过 `codex --profile <profile>` 启动。供应商覆盖记录绑定到项目 ID，同路径同 Shell 的两个项目可以分别选择不同供应商。
- **Claude 启动前同步 cc-switch**：内部终端启动 Claude 项目时会按项目记录中的 `providerId` 重新读取 cc-switch 并刷新 settings 文件，避免 cc-switch 配置改动后继续使用旧快照。
- **WSL 供应商配置路径修复**：WSL/Bash 终端启动 Claude 时会把 `--settings` 的 Windows 路径转换为 `/mnt/...`；Codex 在 WSL 终端下也会把 `CODEX_HOME` 转为 `/mnt/...`，避免 Linux 内提示配置文件不存在。
- **统一用户数据目录**：数据库、Store 配置、日志、Claude settings 与 Codex profile 统一放到用户目录 `.cli-manager` 下；首次启动会从旧 Tauri 数据目录复制已有数据库和 Store 文件，目标已存在时不覆盖，避免升级丢失已有数据。

### 调试诊断

- **PTY 滚动相关 VT 序列诊断**：调试模式下 PTY 输出会统计影响滚动条的关键控制序列（alt-screen 进出 `?1049h/l`、清屏 `2J`、清回滚 `3J`、滚动区域 DECSTBM、RI），首次出现即记 debug 日志，会话结束输出汇总；用于对比不同机器上 Codex 滚动条有无差异的字节流证据，正常模式零开销。
- **OOM 诊断日志**：为 AI Replay 快照、历史详情/统计和子 Agent transcript 链路补充 WebView 控制台与后端日志，输出事件数、payload/patch 字节数、历史消息大小和耗时等指标，方便排查 V1.2.3 后的内存峰值问题。
- **OOM 风险缓解**：为活动终端写入队列、子 Agent transcript、Replay 事件内存缓存和 Replay Git 快照增加硬上限；高吞吐输出或超大 diff 场景下优先保留最新内容并丢弃旧积压，避免少量窗口也能把 WebView 内存打满。
- **PTY 启动日志增强**：后端新增 `pty shell launch` debug 诊断日志，输出请求的 shell、最终 `shell_key`、可执行文件、启动参数、是否以 login shell 启动和工作目录，便于继续定位不同机器上内置终端环境差异。

### 终端与 macOS 兼容性

- **macOS 内置终端恢复 login shell 环境**：内置 PTY 在 macOS 上启动 `zsh` 时会显式追加 `-l`，启动 `bash` 时会显式追加 `--login -i`，使 `~/.zprofile`、`~/.bash_profile` 等登录环境配置重新生效，修复部分机器中内置终端缺少 PATH / 环境变量的问题。[#74](https://github.com/dark-hxx/CLI-Manager/issues/74)
- **字体选择兼容性修复**：应用字体写入 CSS 前会统一规范化系统字体选项、系统字体 fallback 与自定义字体栈，兼容带空格、逗号、中文或其他需要转义的字体名，避免设置页导航和部分区域继续使用默认字体；终端字体归一化不再把具体字体排到 `monospace` 后面，选择任意可用系统/自定义字体后下拉框不再误显示为“当前自定义（保留）”，内置终端也会实际使用该字体。

### 终端

- **终端可见性恢复修复**：修复项目终端首次打开或切换标签/侧边面板后偶发白屏、历史输出与 prompt 延迟成批补刷的问题；当终端从隐藏恢复可见时，会重新拉起积压写队列并主动刷新 viewport，避免输出看起来像“命令丢失”。
- **终端可见性回归测试**：新增针对终端可见性恢复逻辑的回归测试，覆盖隐藏终端恢复可见时的 active write queue 重调度与 viewport 刷新决策，降低后续改动再次引入白屏补刷回归的风险。

### 界面优化

- **调试模式位置与 F12 DevTools**：设置页“调试模式”从终端设置移动到通用设置底部；开启后允许按 F12 打开 DevTools，关闭时 F12 不再触发 DevTools。
- **历史用量分析图表配色优化**：历史/ccusage 分析图表改用更适合深色背景的蓝、青、珊瑚、琥珀色板，并将会话热力图改为蓝色阶，减少荧光绿、亮黄和紫色大面积冲突。
- **Git 变更面板头部样式调整**：取消终端侧栏内嵌 Git 变更面板头部的渐变背景，保留分隔线层级。
- **文件浏览器按钮样式调整**：文件浏览器顶部搜索、刷新、返回按钮改用更克制的局部背景，避免深色面板下出现突兀亮块。
- **文件浏览器悬浮样式统一**：文件树行悬浮背景改为与 Git 变更文件树一致的青色弱提示，降低左侧文件浏览和右侧 Git 面板的交互割裂。
- **终端分屏分割线可见性优化**：终端多 Pane 之间的拖拽分割条增加默认分隔线、悬浮高亮和拖动高亮，降低分屏边界不明显的问题。

### 开发流程

- **Trellis 启动版号确认**：本地 Trellis 工作流现在要求在进入会写文件的任务前，先确认本次变更应归入 `CHANGELOG.md` 的哪个版本；如果用户没有提供版本号，则必须先确认后再继续，不再猜测正式发布版本。
- **应用日志轮转规则**：CLI-Manager 应用日志文件超过 10MB 后会归档为 `cli-manager-yyyyMMdd-01.log` 这类按日期递增的文件名，每天从 `01` 重新编号，并自动清理 7 天前的归档日志。

### 使用统计

- **OpenRouter 缓存价格解析修复**：修复模型价格同步时未读取 OpenRouter 返回的 `input_cache_read` / `input_cache_write` 字段，导致历史用量分析和实时统计在缓存命中占比较高时明显低估金额的问题。
- **历史价格回填兜底**：已落库但被错误写成 `0` 的 OpenRouter 缓存单价，现在会优先从保存的 `raw_json` 恢复，再推送到后端价格缓存，无需手动重建历史索引。
- **历史统计按当前价格重计费**：历史统计、今日项目用量等聚合视图不再直接复用旧索引里的金额字段，而是按当前模型价格对缓存 Token 重新计费；同步或加载模型价格后会立即失效金额聚合缓存，避免继续显示旧金额。

### 项目列表与终端聚焦

- **项目列表默认聚焦终端**：左侧点击项目会直接将右侧终端区域过滤为该项目已打开的终端，并保留“全部终端”入口用于切回全局终端列表。
- **项目终端数量展示**：项目列表项新增当前已打开终端数量提示，便于在左侧快速判断项目活跃度。
- **Hook 通知跳转聚焦修复**：修复开启“按项目聚焦终端”后，从应用内 Hook 弹框或 Windows 系统通知点击“查看”时，如果目标终端属于其他项目，终端区域和左侧项目选中态不会同步切换的问题。

### 终端

- **后台终端切换滚动修复**：多个终端同时输出时，切回后台累计输出的终端会先追平缓存再显示最终画面，避免从旧位置一路滚到最新输出造成视觉跳动。
- **Claude Code 浅色终端条纹修复**：浅色终端主题下仅对 Claude Code 的 diff/patch 行做背景与前景色归一化，避免 ANSI 红绿整行背景形成刺眼条纹，并为 slash 命令菜单补齐浅色选中背景；Codex 继续沿用既有浅色终端背景处理逻辑。
- **终端标签列表浮层修复**：终端标签溢出列表改为跟随当前终端菜单配色的实色背景，去除玻璃模糊导致的后方终端文字透出和发虚问题。
- **终端粘贴格式化**：终端所有粘贴入口都会先去除首尾换行；`Ctrl+Shift+V` 粘贴多行内容时还会自动用单引号包裹，避免多行文本被逐行立即发送。

### 终端侧栏

- **终端操作侧栏背景修复**：终端右侧操作栏背景改为跟随终端侧边面板皮肤/终端主题变量，不再被系统浅深主题覆盖。

### 项目协作

- **Issue 模板规范化**：新增中英文 Bug、Feature、Question 三类 GitHub Issue Forms；Bug 反馈强制填写 CLI-Manager 版本、操作系统和终端类型，减少缺失环境信息导致的来回追问。

### AI Replay

- **Replay 回滚 / Fork 二次确认修复**：AI Replay 中的回滚与 Fork 改为统一使用应用内确认弹框；修复原生二次确认样式与整体界面不一致，以及确认前可能提前触发执行的问题。
- **Replay 当前会话聚焦收敛**：Replay 主视图默认绑定当前聚焦内部终端的当前会话，不再在顶部平铺所有已记录会话；历史 Replay 会话改为通过头部“历史会话”入口切换查看，降低首次理解成本。
- **Replay 会话标题语义优化**：会话主标题优先使用首条用户 prompt 的截断文本，不再直接把 `Codex CLI running/done` 一类技术状态当作会话名；当前/历史状态下的运行状态改为副信息展示。
- **Replay 时间轴倒序展示**：AI Replay 时间轴现在按最新事件优先展示，默认状态下聚焦最新匹配事件，避免每次打开都要滚到底部看最近进展。
- **Replay 窄窗口布局修复**：当应用窗口高度或宽度缩小时，Replay 面板中的统计卡、详情指标、快照操作和详情区改为自适应收缩，避免时间轴与详情模块互相挤压或视觉重叠。

## [V1.2.3] - 2026-06-29
### 性能与交互体验

- **启动阶段减负**：应用启动时优先加载项目列表，延后项目路径健康检查、供应商徽标探测和部分设置修正逻辑，减少首屏进入时的阻塞感。
- **设置加载提速**：设置初始化改为批量读取本地 store，避免逐项串行 `await`，并将默认 Shell 修正、终端背景图存在性检查下放到首屏之后处理。
- **历史页首开优化**：首次进入历史会话时只加载会话列表，不再自动打开第一条详情，降低历史工作区首开等待时间。
- **历史列表索引复用**：历史列表按项目/来源筛选时优先复用已刷新的索引结果，减少重复文件扫描与 fingerprint 计算。
- **终端标签稳定性优化**：收窄终端标签页渲染影响范围，减少无关 Pane 跟随刷新；同时修复历史页开关时终端标签栏因溢出控制显隐导致的左右晃动。
- **设置弹窗关闭闪烁修复**：调整设置窗口关闭时的尺寸恢复与 Mantine 样式注入方式，避免关闭设置页时窗口闪烁、黑屏或多次重绘。
- **设置页 Mantine 样式回滚**：回滚 `2a5a46d` 在设置弹窗 `MantineProvider` 上禁用 CSS variables / global classes / static classes 的改动，恢复浅色主题分段文字、滑块进度、开关开启态，以及深色主题下表单控件的正常显示。
- **终端主题模式显示修复**：修复 `Settings -> Terminal -> Terminal Theme Mode` 中 `Follow App / Independent` 选中后文字不可见的问题。
- **历史与终端回归验证**：保持项目列表加载、历史搜索入口、手动打开历史详情、常用页面切换等核心路径行为正常。

### 项目列表与终端聚焦

- **项目列表瞬时搜索**：左侧项目列表支持在聚焦状态下直接输入英文进行搜索，也支持在项目列表内按 `Ctrl+F` 呼起搜索框；搜索框不常驻，清空关键词或按 `Escape` 即可退出。
- **项目级终端聚焦模式**：新增终端设置开关“按项目聚焦终端”，默认关闭；开启后点击项目只展示该项目关联的终端与 sub-agent transcript，并提供“全部终端”虚拟项随时切回全局视图。[#70](https://github.com/dark-hxx/CLI-Manager/issues/70)
- **项目树键盘焦点修复**：点击左侧项目列表空白区域也会回到项目树焦点，允许继续直接输入搜索，并在项目树任意焦点位置通过 `Escape` 退出搜索。
- **项目级空状态**：按项目聚焦模式下，如果选中项目没有打开终端，右侧会显示项目级空状态，并支持直接为该项目启动终端。

### AI Replay

- **当前会话 AI Replay 侧栏**：新增当前会话级 AI Replay 侧栏，支持持久化展示 Hook 事件时间轴，并可基于代码快照执行回滚或 Fork；相关入口默认关闭，按现有设置开关控制显示。
- **Replay 侧栏布局对齐优化**：按参考图收敛 AI Replay 右侧栏的头部、会话卡片、统计卡、时间轴和详情区比例与间距，避免面板整体显得过宽、过挤，和其他右侧工具栏保持更一致的视觉尺度。
- **时间轴与详情区可读性优化**：拉开时间列、节点竖线、事件标题和状态标签的间距，减少拥挤感；下方“事件详情 / 代码快照详情”改为固定高度并在内容超出时使用内部滚动。
- **代码快照查看操作恢复**：修复代码快照详情底部“查看”按钮始终禁用的问题；当快照包含 patch 时，可直接打开 Diff 视图查看该次快照的代码变更，再决定是否回滚或 Fork。

### 终端

- **终端右键清屏**：终端右键菜单新增“清屏”操作，通过向当前 PTY 发送 Ctrl+L 清空或重绘当前终端内容，避免绕过输入路径影响输入法候选框位置。
- **终端 Tab 栏占位回滚**：回滚 `ed0ccf3` 引入的 overflow 控件“隐藏但占位”逻辑，修复内部终端 Tab 栏左侧长期残留空白的问题。
- **终端标签关闭确认稳定性修复**：为关闭终端标签页前确认气泡补充短暂的 outside-interaction guard，修复确认按钮弹框刚出现就立刻消失、几乎无法点击的问题。
- **Codex 启动滚动修复**：修复直接启动 Codex 命令时终端残留半屏滚动或首屏位置异常的问题，启动前自动清屏，保持新会话、分屏和恢复会话的首屏显示稳定。
- **Codex 深色主题背景图黑块修复**：修复深色主题下启用终端背景图时，Codex / Claude TUI 输出中的 ANSI 背景色或反色视频被渲染成不透明黑块的问题；背景图模式下会禁用 WebGL 渲染并对已知 AI TUI 可见区做透明背景归一化处理。[#68](https://github.com/dark-hxx/CLI-Manager/issues/68)
- **Codex 浅色终端输入区黑底修复**：修复浅色终端主题下 Codex TUI 输入区偶发残留黑底/黑框的问题；浅色终端下会对 Codex 已知输入区背景做可见区归一化处理，Claude 保持原有显示不变。

### 主题设置

- **默认主题改为跟随系统**：新安装或未保存主题设置的用户，应用主题默认改为跟随系统；浅色默认配色改为“翡翠雾”，深色默认配色改为“终端控制绿”。
- **终端默认继续跟随应用主题**：内置终端默认仍使用“跟随应用”模式，并同步调整深色自动终端主题映射，使默认深色终端风格更贴近绿色终端观感。
- **浅色主题视觉层级优化**：增强浅色主题下项目树、终端标签、底部侧栏按钮、右侧终端操作栏和工具按钮的文字/图标对比、边框与选中态层级，让密集界面状态更容易辨认。

### 历史会话

- **历史详情上下文可读性优化**：历史详情上下文中的 Token 构成和当前 Token 分布改用更高对比度的固定色板，并在图例中直接显示各项数值；小比例分段保留最小可见宽度。
- **历史详情性能收敛**：历史详情在“原文/上下文”视图下不再构建过程模型，减少大历史会话切换时的无用计算。
- **Markdown 代码块跟随主题**：历史详情与 Markdown 内容中的代码块会在浅色界面下使用浅色高亮主题，不再固定为深色 `oneDark`。
- **历史会话浅色主操作强化**：增强浅色主题下“继续对话”按钮的边框、底色与悬停态对比度，避免主操作在浅色界面中发白不明显。
- **历史会话关闭按钮对齐修复**：修复历史会话关闭按钮图标视觉偏移的问题，使按钮在紧凑工具栏中保持居中对齐。

### 终端

- **终端字体族归一化**：非等宽字体（如微软雅黑）作为终端字体时会自动补入等宽字体优先级，避免 xterm 字符间距异常拉大，同时设置页预览与实际终端保持一致。

### 开发体验

- **Codex 输入法重复上屏诊断日志**：补充 Codex 中文输入在 `compositionend` 附近的重复上屏诊断日志，便于继续定位“候选词确认后偶发重复写入”的问题；本次仅增加日志，不改变输入行为。
- **Trellis 任务交付规则收敛**：本地 Trellis 工作流新增开始实现前的远端更新检查（先看当前工作区，再检查远端跟踪分支是否领先，本地落后时先拉取），并要求任务收尾时同步维护 `CHANGELOG.md`；用户主动给出 issue 时，提交信息需要关联 issue；涉及产品功能变更时，还要同步更新 `docs/功能清单.md`。同时放宽无任务入口，允许边界清晰的简单小改直接 inline 处理。

### Git 变更

- **Git 变更复制 AI 路径**：Git 变更树的文件和目录右键菜单新增“复制 AI 路径”，按所属项目生成可直接给 AI 使用的路径块。
- **Git Diff 浅色主题适配**：Git 变更 Diff 弹窗改为使用应用主题变量，浅色主题下代码区、行号区、hunk、增删行和语法高亮不再固定深色背景。

### ccusage 与 WSL

- **WSL 手动安装与状态检测调整**：优化 ccusage 在 Windows + WSL 场景下的手动安装入口、状态检测与界面反馈，减少路径或环境不一致时的误判，并补齐相关中英文文案。
- **WSL 历史作用域与 ccusage 刷新修复**：修复 WSL verbatim UNC、`wsl$` 与 `wsl.localhost` 路径前缀不一致导致历史会话文件被误判越界的问题；同时将 ccusage 调用统一为 `bun x ccusage`，避免刷新统计时命令解析失败。

### 历史会话

- **历史会话列表支持批量删除**：历史列表新增批量选择与批量删除能力，便于集中清理无用会话记录。
- **批量删除交互与样式收敛**：调整批量删除入口、选中态与文案细节，降低误操作感并统一列表交互风格。

### 命令模板

- **全局命令模板空命令修复**：修复命令模板在全局作用域下保存空命令，以及侧边栏作用域下拉行为异常的问题，避免模板编辑与筛选状态错乱。

### 开发体验

- **本地 Tauri 配置补充**：新增本地 Tauri 配置文件，便于开发环境按本地需要覆盖配置，同时不影响默认仓库配置。
- **WSL 历史作用域排查日志**：补充历史会话文件作用域校验的 debug / warn 日志，便于定位 WSL 路径前缀和越界判定问题。

## [V1.2.2] - 2026-06-28

### 终端

- **浅色终端背景与 TUI 输入区修复**：修复浅色主题下内置终端背景图和默认浅色背景导致 Claude / Codex 输出发灰、字体重叠、输入框残留黑底的问题；终端透明背景改为按主题亮度合成，并在浅色主题下对 xterm TUI 输入行的显式背景和大面积反色视频做可见区归一化处理。[#64](https://github.com/dark-hxx/CLI-Manager/issues/64)

### 终端侧栏

- **实时统计最新变更 Diff 崩溃修复**：修复实时统计侧边栏点击“最新变更”查看对比时因 Diff 弹窗默认消息数组引用不稳定触发最大更新深度错误、以及无容器 Portal 定位不当导致黑屏的问题；历史会话 Diff 弹窗行为保持不变。

### Hook 通知

- **系统通知点击跳转终端**：Claude / Codex Hook 系统级通知改为可交互通知，点击通知正文或“处理”按钮会唤起 CLI-Manager 并切回对应终端；目标终端已关闭时会聚焦应用并提示目标已关闭。
- **跨平台通知回调收敛**：Windows / macOS / Linux 统一通过原生通知响应事件回到前端；WSL 仍保留 Windows Toast fallback，通知失败不会影响应用内 toast 和标签状态。

### 开发体验

- **开发版单实例兼容正式版**：
pm run tauri dev` 自动使用 dev Tauri 配置，并通过版本化单实例锁与已安装正式版共存；dev 仍共享正式版数据目录，避免项目和设置配置丢失。

### macOS 兼容性

- **macOS Dock 图标点击恢复窗口**：注册 `RunEvent::Reopen` 事件，当用户在 macOS 上点击 Dock 图标且应用无可见窗口时，自动唤回主窗口。
- **macOS 设置弹窗顶部偏移修复**：通过 
avigator.platform` 检测 macOS 环境，设置弹窗 `top-0` 而非 `top-[26px]`，消除设置页面顶部多余间隙。

### 界面优化

- **Sonner Toast 添加关闭按钮**：为所有 Toast 通知添加可手动关闭按钮，默认位于右上角；悬停时变色为系统危险色（红色），提升通知的可操作性。

### 主题设置

- **主题选择面板按当前主题动态显示**：亮色主题时隐藏暗色色板选项，暗色主题时隐藏亮色色板选项，系统模式时两者皆显示；减少无效选项干扰，设置界面更清爽。

## [V1.2.1] - 2026-06-26

### Codex 子 Agent Transcript 绑定修复

- **修复 Codex 子 Agent 不自动进入右侧 Pane**：新增对 `~/.codex/sessions/**/rollout-*.jsonl` 的发现与订阅逻辑，按子会话 `session_meta.payload.parent_thread_id` 绑定父会话，解决 Codex sub-agent 没有 `agentTranscriptPath` 时无法自动打开 transcript 的问题。
- **保持同 Pane 多 Tab 聚合**：同一父会话下的多个 Codex 子 Agent 继续复用已有 sub-agent pane，以多标签方式追加显示，不再错误拆出新分屏。
- **补齐晚到 transcript 的兜底处理**：`SubagentStop` 阶段如果 Codex transcript 才可发现，也会继续尝试关联并订阅，减少空白 tab 或无内容面板。
- **优化等待态提示文案**：子 Agent transcript 等待态改为通用描述，明确 CLI-Manager 只会按当前父会话关联对应 transcript，不会扫描无关终端输出。

### Hook 设置

- **Hook 模块按需选装**：Hook 设置页支持按卡片粒度单独安装或卸载 Claude / Codex 各模块，不再只能整组写入；保留底部整组安装/卸载入口，并继续兼容现有状态展示与通知开关。
- **子任务分屏开关**：Hook 设置补充子任务自动分屏开关，允许用户按需控制子任务终端是否自动拆分到独立 Pane。

### 应用启动

- **单实例启动**：应用已在后台运行时，再次从桌面或任务栏启动不会创建第二个 CLI-Manager 进程，而是直接唤醒并聚焦现有主窗口。
- **退出时清理 PTY 会话**：应用退出前会批量关闭仍由 `PtyManager` 管理的 PTY 会话；Windows 下关闭终端时优先清理对应进程树，减少 `codex.exe`、`bash.exe` 等子进程残留。

### 设置页

- **调试模式卡片样式统一**：设置页中的“调试模式”开关改为与相邻开关一致的卡片包裹结构，保持现有 `debugMode` 读写逻辑、国际化 key 与 `aria` 行为不变。
- **记住上次设置页**：设置弹窗会记住上次打开的设置模块，再次进入时直接恢复到该页面。
- **侧边栏设置页**：新增独立侧边栏设置页，集中管理侧栏行为、终端侧边面板皮肤和实时统计卡片可见性。
- **设置页视觉修正**：加粗设置侧边栏导航文字，并调整模型价格、供应商相关设置区域的字体、按钮、分段控件和表格密度。
- **模型价格同步范围修正**：远程价格同步改为按当前筛选范围执行，缺失、已保存、候选等视图不会再无差别同步全部模型。

### 终端侧栏与侧边面板

- **文件浏览器迁移到终端侧栏**：项目文件浏览入口从主侧栏迁入终端侧边栏，与实时统计、Git 变更面板统一入口和面板容器。
- **侧边面板切换修复**：合并侧边面板默认宽度加宽并禁止顶部 Tab 文案换行；修复先打开实时统计后切换 Git 变更 / 文件导致 React Hooks 顺序异常和黑屏的问题；右侧文件面板不再强制左侧项目树切换为文件树，左侧文件浏览仅由项目右键入口显式进入。
- **侧边面板皮肤统一**：实时统计、Git 变更、文件浏览侧边面板统一使用终端主题变量，改善浅色、暖色主题下的背景、边框和文字对比。
- **实时统计卡片增强**：实时统计面板新增模型思考强度展示，并为 Shell 信息补充终端图标；历史解析同步提取 Codex `reasoning_effort`。
- **变更展示增强**：Git 变更和历史 Diff 展示补充最新变更卡片与结构化 Diff 样式，提升终端侧栏内的变更可读性。

### 终端

- **Git Bash 首次启动卡住修复**：Windows 下项目终端使用 Git Bash 时，默认按交互式 login shell 启动，运行监控 rcfile 会先加载 `/etc/profile`；同时保留项目工作目录并延后首段输出，避免首个提示符过早发出后被前端订阅时序吞掉。
- **Codex Git Bash 浅色输入区修复**：浅色终端主题下通过 Git Bash 启动 Codex 时，会在用户未显式配置 `tui.theme` 的情况下临时追加 `-c tui.theme=catppuccin-latte`，绕过 Codex 启动期 100ms 终端背景探测竞态；项目配置和持久化 session 仍保留用户原始命令。
- **鼠标侧键切换标签**：鼠标侧键前进/后退可在终端标签间切换，并阻止浏览器默认导航行为。
- **浅色终端空状态修复**：终端空状态移除渐变覆盖并提高浅色主题对比度，避免文字发灰或背景割裂。
- **终端圆角露黑修复**：终端容器背景改为跟随当前终端主题，并让内部主区域继承圆角和背景，修复浅色主题右侧圆角露黑。

## [V1.2.0] - 2026-06-25

### Codex 项目级供应商切换

- **Codex 项目级供应商切换**：支持对 `cli_tool = "codex"` 的项目选择 `app_type = "codex"` 供应商；项目级覆盖写入 CLI-Manager 自身的 `provider_overrides`，不再误写项目 `.codex/config.toml`。
- **启动时自动注入 Codex profile**：为选中的 Codex 供应商生成 `$CODEX_HOME/cli-manager-*.config.toml`，内部终端启动 `codex` 项目时自动追加 `--profile`，并通过 PTY 环境变量注入密钥，避免把 secret 落盘到 profile 或命令行。
- **生成 profile 自动清理**：当项目恢复跟随全局、删除项目或更换供应商后，CLI-Manager 会清理未再被任何项目引用的 `cli-manager-*.config.toml`，但不会删除用户自己维护的 Codex profile。
- **项目树供应商徽标恢复**：Claude 与 Codex 的项目级供应商徽标统一走 `providerBadges` 数据流，项目树重新显示对应厂商 SVG，不再退化成纯文字标签。

### 终端分屏

- **分屏 Pane 全屏/还原**：多 Pane 布局下每个 Pane 标签栏新增全屏按钮，点击后当前 Pane 进入与沉浸式全屏一致的放大状态；再次点击缩小按钮可恢复进入前的分屏布局，Pane 位置与比例保持不变。[#56](https://github.com/dark-hxx/CLI-Manager/issues/56)

### 历史用量分析

- **历史统计图表迁移到 Recharts**：历史用量分析看板的 Token/费用趋势、Token 构成、项目排行、模型排行、来源对比、小时活跃和热力图统一改为 Recharts 渲染；保留项目筛选、时间范围、手动刷新、点击项目过滤与日期/小时下钻交互。
- **历史统计请求接入 React Query**：历史统计项目选项与统计 payload 改由 TanStack React Query 管理缓存、加载、错误和强制刷新；实时终端统计继续保持原有链路，不改变后端 IPC payload。
- **历史统计口径修正**：`history_get_stats` 改为按每条去重 usage 事件的时间戳聚合 Token、费用、模型分布、日期趋势和小时分布；缺少时间戳时才回退到会话更新时间，避免跨天会话的用量全部落到最后修改日。
- **会话计数去重**：统计范围、项目、来源、模型、日期和小时桶中的会话/消息数按唯一会话身份去重，避免同一会话多条 usage 事件导致会话数虚高。
- **图表配色与提示统一**：历史分析与 ccusage 分析采用更稳定的输入/输出/cache/总量色板，并统一 tooltip、坐标轴和峰值标记，减少不同主题下曲线撞色。

### 项目文件浏览器

- **文件搜索性能优化**：文件树搜索支持按文件名和项目相对路径匹配，跳过 `.git`、`.trellis`、
ode_modules`、`dist`、`build`、`target` 等重目录，并限制最大结果数，减少大项目搜索卡顿。
- **全项目代码片段搜索**：文件浏览器搜索区新增「文件 / 代码」模式切换；代码模式由 Rust 后端在项目根目录内扫描 UTF-8 文本文件，返回文件路径、行号、命中行和上下文片段。
- **搜索请求防抖与过期保护**：前端搜索增加 220ms 防抖和请求序号校验，快速输入或慢请求返回时不会用旧结果覆盖新查询。
- **命中行跳转高亮**：点击代码片段搜索结果会打开对应文件，自动切到源码视图，滚动到命中行并高亮当前行与匹配片段。
- **搜索文案国际化**：新增搜索模式、空状态、加载状态、行号和错误提示的中英文文案。

### 国际化

- **英文界面补齐**：补齐设置页、右侧操作栏、命令模板/历史悬浮框、历史会话详情、Git 变更面板、项目文件浏览器、历史用量分析、实时统计与 ccusage 分析的中英文文案。
- **通知与 Hook 文案国际化**：系统内 toast、系统通知以及 Hook 相关通知改为按当前语言输出，避免切换英文后仍显示中文。
- **历史详情变更页修复**：历史记录详情的「变更」事件从过程模型源头生成本地化标题和描述，切换英文后“来自消息”等文案会同步变为英文。
- **时间格式修复**：界面语言切换到英文时，侧栏底部时间继续使用 24 小时制，避免 `15:31` 变成 `03:31`。
- **项目规则补充**：在项目规约中明确新增/修改前端可见文案必须同步兼容 `zh-CN` 与 `en-US`，覆盖 tooltip、菜单、toast、系统通知、统计、历史与 Hook 通知脚本等场景。

### 规约与工程化

- **文件命令合约补齐**：项目文件命令规约新增 `file_search_content`、搜索目录跳过、结果上限、UTF-8/大文件处理和测试要求，明确全文搜索必须由 Rust 侧负责项目根目录边界与安全限制。
- **历史统计合约补齐**：历史统计规约新增 usage 事件时间分桶和唯一会话计数要求，并补充跨天用量测试约束。
- **GitNexus 索引信息同步**：更新项目说明中的 GitNexus 符号和关系数量，保持代码智能索引信息与当前仓库一致。

## [V1.1.9] - 2026-06-24

### 文件浏览器与文件预览

- **文件树拖拽移动优化**：文件浏览器内部拖拽改为移动文件/目录，支持拖到目录、文件所在目录或项目根目录；禁止移动到自身、同目录或子目录，避免无效/递归移动。
- **文件树刷新稳定性修复**：复制/移动后按受影响目录批量刷新，并保留已加载的展开子树，避免展开状态还在但子目录内容被浅层刷新清空、滚动位置跳动。
- **折叠目录聚合修复**：自动折叠目录聚合改为递归收集，避免只有单个被折叠目录组时不显示或层级丢失。
- **文件菜单图标收敛**：文件右键菜单补齐重命名、复制、粘贴等图标，并移除单独“移动”菜单项，移动统一通过拖拽或剪切/粘贴完成。
- **文件预览主题一致性**：文件编辑器 Pane 跟随当前终端主题背景与前景色，Monaco 明暗主题根据终端背景亮度切换，Markdown 和图片预览同步使用终端风格变量。
- **禁用 WebView 原生拖放**：Tauri 窗口关闭系统原生 drag/drop，避免文件树自定义拖拽被 WebView 默认文件拖放行为打断。

### 历史会话与子 Agent

- **历史会话恢复终端**：历史列表右键菜单新增“恢复会话”，可按会话来源执行 `claude --resume` 或 `codex resume --no-alt-screen`，并尽量匹配项目路径、Shell 与环境变量后打开终端继续会话。
- **历史列表按钮强化**：刷新按钮使用主色强调，关闭历史按钮使用红色背景，提升历史侧栏顶部两个高频动作的可识别性。
- **历史列表折叠修复**：项目筛选下拉仅在打开瞬间默认折叠分组，用户展开后的状态不再被重新渲染覆盖。
- **子 Agent 树形展示优化**：子会话列表增加连接线、Subagent 标识与更紧凑行高，父会话展开按钮改为明确的左右/上下箭头。
- **历史原文折叠稳定性修复**：折叠消息从 `details` 改为显式按钮状态，并在虚拟列表中重新测量高度，避免展开/收起后列表高度和定位错乱。

### 项目文件浏览器与编辑器

- **项目文件浏览入口**：项目右键菜单新增「浏览文件」，可将侧栏切换为当前项目的文件树，并在主工作区打开项目级文件编辑器 Pane；同一项目重复打开时复用已有 Pane。
- **文件操作能力**：文件树支持搜索、刷新、创建文件/文件夹、重命名、删除、复制与移动；文件写入、复制、移动和删除统一走 Rust 后端命令，并限制在项目根目录内。
- **Monaco 编辑器接入**：文本/代码文件使用 Monaco 编辑，支持按扩展名识别语言、dirty 状态、显式保存和 `Ctrl+S` 保存；Markdown 预览复用现有 Markdown 渲染组件，图片文件走后端读取后预览。
- **未保存保护**：切换文件或关闭编辑器 Pane 时，如果当前文件存在未保存内容，会提示保存、丢弃或取消，避免静默丢失编辑内容。

### 文件树与 Git 状态

- **文件 Git 状态着色**：项目文件浏览器按现有 Git 变更数据展示文件状态，修改、新增/未跟踪和未保存编辑状态使用不同文字颜色区分。
- **创建入口收敛**：移除文件浏览器顶部显式新建按钮，保留目录右键和空白区域右键的新建文件/文件夹操作，减少侧栏顶部噪声。
- **目录自动折叠**：文件树默认折叠 `.git`、`.trellis`、
ode_modules`、`target`、`dist` 等本地工具/产物目录，并支持按项目忽略或恢复特定目录。
- **文件树交互增强**：支持 `F2` 原地重命名、`Ctrl/Cmd+C/X/V` 复制/剪切/粘贴文件，目录链显示统一改为 `/` 分隔。
- **AI 路径复制**：文件、目录、搜索结果和项目根节点支持复制 AI 路径或目录树；新增 `Alt+P` 快捷键复制当前文件/目录 AI 路径。
- **终端文件拖拽**：从文件浏览器拖拽文件/目录到内置终端时，按当前项目 CLI 自动生成 Claude/Codex 友好的路径文本；从系统文件管理器拖入终端时自动粘贴 shell 引号包裹的本地路径。

### 历史会话体验

- **历史列表加载优化**：复用历史索引缓存和文件 fingerprint，减少按项目筛选时的重复扫描；会话详情自动打开增加短延迟，避免列表刷新期间阻塞 UI。
- **会话标题提取优化**：Codex 内部上下文、`AGENTS.md` 注入内容、system reminder 等不再被误当作会话标题，优先从真实用户目标或首条有效用户消息提取标题。
- **历史元数据匹配增强**：别名、收藏和标签支持按 `source + session_id` 或 `source + file_path` 回填，降低会话 ID 变动导致元数据丢失的概率。
- **会话原文折叠**：系统注入、工具输出和非用户消息默认折叠预览，搜索命中或聚焦时自动展开；`codex_internal_context` 按历史 transcript 渲染层统一处理。
- **历史筛选图标优化**：项目筛选下拉使用对应 CLI 供应商图标，选中项目后筛选按钮同步展示项目图标。

### WSL 子 Agent Transcript

- **WSL Claude 子 Agent 独立转录**：Hook payload 透传 WSL 发行版信息，后端支持解析 Linux/WSL 路径并发现独立子 Agent JSONL，减少 WSL 场景下降级为 lifecycle-only 的情况。
- **父会话保护不变**：当无法确认独立子 Agent transcript，或检测到路径等同父 transcript 时，仍不渲染父会话内容，避免重复显示主会话输出。

### 终端与快捷键

- **终端文件路径粘贴**：内置终端新增拖拽接收区，支持 WebView 文件拖放事件和文件树自定义 MIME 数据两种来源。
- **快捷键补充**：快捷键设置页新增 `Copy AI` 动作，可配置复制当前文件浏览上下文的 AI 路径。

### 设置与文档

- **设置页收敛**：通用设置移除「项目树徽章」可见开关，保留现有存储字段与侧栏渲染行为不变。
- **文件浏览器偏好持久化**：新增按项目记录的自动折叠忽略列表，并在加载设置时清洗非法路径片段。
- **远程主分支同步**：合并 `origin/master` 最新 README 更新，并同步新增的微信群二维码资源。

### cc-switch Hook 防覆盖保护

- **新增 cc-switch 通用配置保护**：Claude/Codex Hook 安装、卸载与状态检测会同步 cc-switch 数据库中的通用配置片段，避免切换供应商时被重写导致 Hook 丢失；支持用户在「设置 -> 供应商」选择自定义 `cc-switch.db` 路径，未配置时使用平台默认 `~/.cc-switch/cc-switch.db`。
- **区分 Claude JSON 与 Codex TOML**：`common_config_claude` 按 JSON 合并 CLI-Manager Hook 命令，`common_config_codex` 按 TOML 仅启用 `[features].hooks = true`，Codex 具体 Hook 命令继续保存在 `hooks.json`，不再误报 Codex 通用配置不是 JSON。
- **Hook 设置页状态反馈**：在系统通知设置上方新增单一 cc-switch 保护状态卡片，展示同步、未检测到、路径无效、WSL 环境不匹配等结果；安装完成后返回重新检测状态，避免写入成功后 UI 仍显示未检测到。
- **Claude Hook 自动修复**：记录用户已安装过 Claude Hook 后，启动/刷新状态时可检测外部覆盖并自动恢复 CLI-Manager 全局 Hook，只显示一次系统内提示。

### 历史会话

- **补回历史会话关闭入口**：在历史会话侧栏顶部新增固定关闭按钮，并在新建、激活、分屏终端以及从项目树打开终端时自动退出历史界面，避免进入历史会话后找不到返回终端的路径。([#48](https://github.com/dark-hxx/CLI-Manager/issues/48))
- **修复无会话空态加载循环**：历史会话列表为空时不再反复自动加载；按搜索、项目和来源筛选展示明确空态提示，当前项目没有 Claude/Codex 会话时正确显示为空。([#49](https://github.com/dark-hxx/CLI-Manager/issues/49))
- **项目右键直达会话历史**：项目右键菜单新增「会话历史」入口，打开时默认匹配当前项目路径与当前 CLI 来源；项目来源筛选下拉默认折叠分组，并支持按项目名、路径或 CLI 输入检索。([#52](https://github.com/dark-hxx/CLI-Manager/issues/52))
- **继续历史对话**：会话详情新增「继续对话」按钮，自动识别历史会话来源与项目目录，新建内部终端执行 `claude --resume <sessionId>` 或 `codex resume <sessionId>`。([#51](https://github.com/dark-hxx/CLI-Manager/issues/51))

### 删除项目树徽章

- **移除项目树徽章功能**：从通用设置中删除「项目树徽章」开关及关联逻辑。项目树不再显示供应商徽标、路径异常警告和分组数量标记，简化侧边栏视觉。([#47](https://github.com/dark-hxx/CLI-Manager/issues/47))

### 批量启动终端分组 Pane

- **新增「批量启动分组 Pane」开关**：在终端设置-终端行为中新增开关，默认关闭。启用后，点击分组启动按钮时，同一分组的终端将放在同一个 Pane 中（多标签），不同分组创建到不同 Pane；嵌套分组按根目录区分。([#38](https://github.com/dark-hxx/CLI-Manager/issues/38))
- **新建 `splitPaneEmpty` 工具函数**：用于在批量启动时按根分组创建新 Pane；终端状态管理库新增同名 store action 封装。
- **分屏方向可配置**：新增 `batchLaunchPaneDirection` 设置（默认左右），在批量启动开关下方提供「上下」/「左右」选项，用户可自定义分屏方向。

### 设置

- **关于模块独立成页**：将原本集成在「通用」页底部的「关于」抽取为独立设置模块，集中展示应用更新、项目介绍、Git 开源地址、操作手册和作者信息。

### 终端 Tab

- **终端 Tab 悬浮信息卡**：Tab 悬停时展示名称、CLI、Shell、项目、路径和短 Session ID；悬浮卡支持从 Tab 移入后保持显示，并提供完整 Session ID 复制按钮，不读取历史、数据库或后端数据，避免影响终端启动速度。

## [V1.1.8] - 2026-06-22

### Hook 系统通知

- **系统级 Hook 通知**：Claude Code / Codex CLI Hook 事件新增操作系统原生通知，支持按事件类型分别控制；任务完成、失败、审批请求与提醒默认开启，会话启动和命令提交默认关闭。
- **跨平台通知桥接**：Windows/macOS/Linux 默认走 Tauri 系统通知能力；WSL 场景保留 Windows Toast fallback，并在通知正文中加入 emoji 与项目状态语义，系统通知失败不影响应用内弹框和标签状态。
- **Hook 设置页优化**：将系统通知事件开关整合到 HookCard 卡片上，移除冗余的系统通知事件列表，每个卡片底部增加铃铛按钮独立控制对应事件的系统通知（灰色铃铛=关闭，蓝色=开启）；Claude 事件从 4 组合卡片展开为 6 独立卡片（会话启动、运行中、待审批、任务完成、执行失败、子 Agent），Codex 事件同步展开；卡片图标统一更新为更语义化的 Lucide 图标（Activity=运行中、Bell=待审批、ShieldAlert=需要审批、XCircle=执行失败、Layers=子 Agent、ToggleRight=Hooks 功能）。
- **Hook 通知弹框位置修复**：恢复为原始 `top-right` 定位（`right: 64px`），避免遮挡右侧终端动作按钮。

### 历史会话过程视图

- **会话详情多视图**：历史会话详情新增「原文 / 过程 / 上下文 / 变更 / 工具 / 子任务」页签，支持从过程、文件变更、工具诊断与子任务线索跳回原始消息。
- **结构化工具事件**：后端会话详情新增 `tool_events`，解析 Claude/Codex 日志中的 tool_use、function_call、custom_tool_call 与 MCP 调用结果，前端展示工具分类、状态、耗时与输入/输出摘要。
- **过程模型聚合**：前端按消息、Diff、Token 增量、错误线索与子任务标记构建会话过程模型，补齐文件变更分组、上下文统计和工具诊断视图。

### Diff 与历史渲染

- **Diff 解析复用**：Diff 解析逻辑从 worker 内联实现抽到共享 `diffParser`，统一支持 fenced diff、unified diff 与 Codex `*** Begin Patch` 多文件块，历史过程视图和 Diff 弹窗复用同一解析结果。
- **历史原文高亮**：历史会话原文渲染拆出专用内容组件，为 transcript 搜索与过程跳转保留高亮入口。

### 终端侧栏与字体

- **统计/Git 面板独立宽度**：实时统计面板和 Git 变更面板从合并侧栏宽度中拆分，分别支持拖拽调整、独立 localStorage 记忆和更窄默认宽度。
- **终端字体选项**：主题设置的终端字体列表新增「微软雅黑」，方便中文输出优先使用更清晰的字体回退。

### 终端修复

- **新建终端继承当前 Tab 上下文**：从终端页、命令面板或快捷键新建普通终端时，继承当前普通 Tab 的工作目录与标题；不继承启动命令、项目环境变量或项目绑定，避免新终端自动执行命令。
- **修复分屏后原 Tab 历史输出丢失**：重构 `SplitTerminalView` 为扁平绝对定位布局，所有终端面板作为稳定 keyed 子节点渲染；分屏操作仅改变布局位置与尺寸，不改变 React 组件父路径，从而避免 `XTermTerminal` 卸载并丢失 xterm.js 内存 scrollback buffer。手动分屏与 sub-agent hook 自动分屏均已修复。
- **修复并发 sub-agent 转录 Tab 重复与丢失**：并发场景下 `AgentToolStart`（仅含 `toolUseId`）与 `SubagentStart`（仅含 `agentId`）无共同 ID，原逻辑导致 2 个子 Agent 产生 4 个 Tab，其中半数空白、半数被自动关闭后整体消失。现改为 `AgentToolStart` / `AgentToolStop` 仅触发 subagents 目录扫描、不创建 UI；真实 Tab 由携带 `agentId` + `agentType` 的 `SubagentStart` 创建，目录扫描负责将内容源升级为 child JSONL。`findSubagentSessionId` 的兜底匹配收紧为「仅当 payload 既无 `agentId` 也无 `toolUseId` 时才按 `parentTabId` 推断」，避免并发误匹配；子 Agent Tab 标题改为 `{agentType} (父Tab名)`，多个同父子 Agent 追加 `#N` 序号。
- **修复 Codex 子 Agent 分屏空输出**：Codex `SubagentStart` 仅提供父 transcript、`SubagentStop` 才带独立 `agentTranscriptPath` 时，前端会先升级既有 pane 到 child JSONL、同步回填订阅前已写入的完整内容，再标记结束；Stop 后延长晚到 transcript pane 可见时间，避免自动分屏成功但输出为空。

### 修复

- **WSL 实时统计读取不到会话**：WSL 环境下扫描 Claude 会话文件时，`find /path -name '*.jsonl'` 的 glob 模式被 zsh 的 
omatch` 选项拦截——zsh 将未加引号的 `*.jsonl` 当作 glob 展开，若无匹配文件直接报错退出，导致 `find` 无法执行、始终返回 0 个文件。已转义 glob 通配符（`\*`）避免 shell 展开。

### 字体设置

- **自定义应用 / 终端字体（#45）**：设置页新增系统字体库读取与可搜索字体下拉，应用字体和终端字体分别配置；字体列表保留分页渲染并支持滚动到底加载下一页，读取失败时回退到内置推荐字体与当前自定义值。

### UI 细节优化

- **会话历史筛选收敛**：移除会话详情内的单会话统计入口；项目来源筛选改为点击展开的树形下拉，保留项目/分组层级，选择项目或「全部项目」后自动收起；从终端 Tab 打开会话历史时继续自动选中当前项目。
- **侧栏与面板紧凑化**：项目侧边栏默认宽度下调并兼容旧默认值映射，实时统计、Git 变更与合并侧栏宽度同步收窄，减少终端空间占用。
- **终端动作侧栏优化**：右侧终端动作栏进一步收窄，按钮默认保持各自高亮色；背景渐变下沉到按钮后方，避免压住交互；会话历史图标缩小到与其他动作图标更一致的视觉尺寸。
- **交互细节**：侧边栏底部统计/设置按钮增加悬浮背景反馈；Git 变更「全部 / 修改 / 新增 / 删除」筛选按钮居中排布。
- **折叠态项目预览**：左侧菜单最小化时，文件夹预览和项目按钮复用 CLI 供应商图标；运行状态点仍优先展示，未知 CLI 保持终端图标兜底。
- **顶部标题栏收窄**：自定义窗口标题栏高度从约 36px 压缩到 26px，窗口控制按钮同步收窄（44×32 → 40×26），保留拖拽、双击最大化与最小化/最大化/关闭交互；同步修复设置页 overlay 顶部偏移（`top-9` → `top-[26px]`）导致的标题栏下方黑边。
- **终端标签栏轻量化**：全局终端 chrome 与 pane chrome 视觉高度收敛到 38px，标签触发器、滚动/列表按钮密度下调，不改变分屏与拖拽逻辑。
- **右侧操作区降噪**：弱化终端动作侧栏与嵌入式 Git 面板的边框、渐变与悬浮反馈强度，降低视觉噪声。
- **移除终端标签悬浮状态框**：去掉终端 Tab 悬浮时显示「状态/会话/更新时间」的多行 tooltip 及其相关代码链路，保留状态圆点的颜色、脉动动画与无障碍 `aria-label`。

## [V1.1.7] - 2026-06-22

### Git 变更树分组展示

- **Group By Directory / Module 切换**：Git 变更面板顶部新增分组模式切换下拉（图标：Directory=文件夹树、Module=分层），支持两种分组方式：
  - **Directory 模式**（默认）：按目录树展示变更，连续单子目录链压缩成两层显示（顶层目录独立一行，后续包路径压缩成第二行），减少深层 Java/package 路径的纵向占用。
  - **Module 模式**：按第一级目录（视为模块）分组，每个顶层目录作为独立的模块根节点（加粗显示），模块内部继续应用 Directory 压缩逻辑。
- **目录链压缩算法**：`collectCompactDirectoryChain()` 从当前目录的唯一子目录开始向下收集连续单子目录链，仅改变显示层级，保留原始树结构、折叠状态、文件路径与暂存操作语义。模块根节点不参与压缩，单独显示模块名。
- **持久化**：分组模式存入 `settingsStore.gitGroupBy`，重启应用后恢复上次选择。
- **数据层**：`gitStore` 新增 `buildTreeByModule()` 函数，按文件路径第一级目录分组构建树；`rebuildTrees()` 根据 `gitGroupBy` 设置动态选择 `buildTree()` 或 `buildTreeByModule()`。
- **类型扩展**：`GitTreeNode` 新增 `isModuleRoot?: boolean` 标识模块根节点，`GitGroupByMode` 类型定义分组模式。

### 子代理 Hook 与转录

- **Claude/Codex 子代理 Hook**：补齐 `SubagentStart` / `SubagentStop` 安装、卸载、状态检查与后端事件白名单；Hook 负载透传 `agentId`、`agentType`、Claude `agentTranscriptPath` 与 Codex `transcriptPath`，并沉淀到 CLI Hook contracts。
- **子代理转录面板**：收到子代理启动事件后自动打开只读转录 pane，订阅 transcript jsonl，支持 `SubagentStop` 后标记结束并延迟关闭；前端路径选择按 `agentTranscriptPath ?? transcriptPath` 兜底。
- **Codex transcript 渲染**：`SubagentTranscriptView` 支持 Codex `response_item` 中的 message / `output_text` / `function_call` 内容，并复用应用 Markdown 渲染器展示子代理输出。
- **Hook 启动修复**：Windows 原生命令使用 PowerShell wrapper 处理含空格的 exe 路径，WSL/POSIX 保持 shell 可执行形式，避免启动时 hook 命令解析错误。

### UI 修复

- **修复项目列表空态横向滚动条**：项目侧边栏在空态（无项目/加载中/折叠态）时出现不必要的横向滚动条。原因是 `overflow-y: auto` 让浏览器将 `overflow-x` 隐式计算为 `auto`，空态组件宽度略微溢出即触发滚动条。给 3 处滚动容器统一添加 `overflow-x-hidden`，锁定只允许纵向滚动。
- **终端 Tab 栏滚动增强**：Tab 数量溢出时新增左右滚动按钮与鼠标滚轮横向滚动（触控板取 deltaX、鼠标滚轮取 deltaY），并将滚动遮罩渐变由 18px 扩大到 36px，避免 Tab 标签被左/右/列表按钮遮挡。新建终端时若已滚动到最右，激活的末尾 Tab 自动吸附顶格，右滚动按钮同步禁用。
- **修复 ccusage 安装弹框被遮挡**：开启 ccusage 统计后若未安装 bun/bunx，点击「安装 Bun/bunx」弹出的确认框被压在统计面板下方（统计面板 `z-index: 57`，而通用 `ConfirmDialog` 基座固定 `z-50`），用户无法点击确认。`ConfirmDialog` 新增可选 `zIndex` prop，`DialogContent` 同步支持 `overlayStyle` 透传到 overlay；ccusage 面板调用时传入 `zIndex={60}` 覆盖到统计面板之上，其余 5 处 `ConfirmDialog` 调用仍用默认 z-50 不受影响。
- **ccusage 工具安装补充结果反馈**：此前点击安装后无任何提示，无法判断成败。安装成功时弹出绿色 toast 并附 Bun/bunx 版本号；命令执行成功但仍未检测到 bunx 时弹出黄色提示引导重启或检查 PATH；失败时弹出红色 toast 附错误信息。

### 终端与子代理分屏

- **子代理自动呈现**：子代理转录以伪会话挂入现有 pane/tree，默认自动显示但不抢主终端焦点；Tab 标题优先使用可读的 `agentType` / 昵称，缺失时回退为「子 Agent」。
- **辅助会话入口**：分屏弹层可按当前会话/项目推断 Claude 或 Codex，并通过内置 pane 启动同类辅助会话；保留普通空终端、项目分屏和复制终端行为。
- **终端动作栏位置**：终端动作侧栏移到终端区域最右侧，位于 Git / 实时统计侧栏之后，原有按钮、拖拽排序与弹层行为保持不变。

### Git 变更与历史 Markdown

- **Git 变更面板紧凑化**：筛选按钮在窄面板下隐藏文字但保留图标、计数、tooltip 与可访问标签；Git 变更面板、实时统计面板和合并侧栏默认宽度下调，减少对终端空间的占用。
- **历史 Markdown GFM 支持**：历史消息 Markdown 渲染接入 `remark-gfm`，补齐表格、任务列表、删除线、引用、分隔线、标题、链接与代码块样式，同时继续禁用 HTML 渲染。

### 其他

- 修复项目列表空态横向滚动条；增强终端 Tab 栏溢出滚动按钮、鼠标滚轮横向滚动与新终端末尾吸附体验。
- 重写项目 `CLAUDE.md`，补充当前架构、命令、调试与关键约束说明。

## [V1.1.6] - 2026-06-18

### WSL Hook 与历史会话支持

- WSL 终端启动时自动通过 `WSLENV` 转发 `CLI_MANAGER_TAB_ID`、`CLI_MANAGER_NOTIFY_PORT` 与 `CLI_MANAGER_NOTIFY_TOKEN`，修复 Claude/Codex 在 WSL 内运行时 Hook 回调环境变量丢失、实时状态无法回传的问题。
- Hook 安装逻辑支持 WSL 配置目录：当 Claude/Codex 配置目录位于 `\\wsl.localhost\...` 或 `\\wsl$\...` 时，写入的 CLI-Manager 可执行路径会转换为 `/mnt/<drive>/...` 形式，避免 Linux shell 执行 Windows 路径失败。
- Hook 设置页新增 Claude/Codex 配置目录手动输入框，可直接粘贴 WSL UNC 路径，作为系统选目录弹窗无法顺畅选择 WSL 目录时的兜底。
- 历史会话项目匹配支持 Windows 路径与 WSL `/mnt/<drive>/...` 路径互通，修复同一项目在 WSL 内产生的 Claude 会话无法归入对应 Windows 项目历史/统计的问题。

## [V1.1.5] - 2026-06-18

### Git 变更面板：推送 / 拉取与暂存模型重构

#### 推送 / 拉取

- **分支状态行**：提交栏顶部新增当前分支与 `↑ahead ↓behind`（待推送 / 落后数）；无 upstream 显示「未跟踪远端」，detached HEAD 单独标识。
- **推送**：ahead>0 或无 upstream 时可点；无 upstream 自动 `push -u origin <branch>` 建立跟踪。
- **拉取（分体按钮，JetBrains 式）**：behind>0 时出现「拉取」按钮，主按钮默认**合并**拉取（`pull --no-rebase --no-edit --autostash`，可快进时自动快进、分叉时生成合并提交）；下拉可选**变基**（`pull --rebase --autostash`）或**仅快进**（`pull --ff-only`）。`--autostash` 自动暂存脏工作区并在完成 / 中止时恢复，分叉场景不再需要切到终端手动处理。
- **冲突处理**：合并 / 变基产生冲突时，冲突文件以独立「C」状态红色标识；面板出现「合并 / 变基进行中」横幅——合并解决后在下方提交即完成，变基解决并暂存后点「继续」（`rebase --continue`，跳过编辑器）；任意时刻可「中止」回到拉取前（依仓库状态自动 `merge --abort` / `rebase --abort`，恢复 autostash），绝不静默丢改动。
- **分支状态扩展**：`git_branch_status` 新增 `pendingOp`（merge / rebase 进行中，变基 detached 期间亦可靠上报），刷新后冲突横幅与「继续 / 中止」入口依然准确。
- **走系统 git**：本地只读用 libgit2，网络操作（push/pull）shell out 系统 `git`，继承用户凭据管理器、SSH 与 git config 代理；错误码映射为可读中文（认证失败 / 远端领先 / 未跟踪远端 / 未配置远端 / 找不到 git）。
- **后端命令**：`git_branch_status`（只读分支 / ahead-behind / pendingOp）、`git_push`、`git_pull`（策略 merge/rebase/ff-only，冲突感知）、`git_pull_abort`、`git_rebase_continue`、`git_commit_paths`（按路径 pathspec 提交）。

#### 暂存模型重构（区分「跟踪」与「本次提交」）

- **未跟踪文件**：复选框改为前端「选中」态——勾选不再立即 `git add`，提交时才统一 add；右键菜单保留真实「加入跟踪（git add）」立即操作；文件始终留在「未跟踪」分组，勾选完全可逆。
- **新增(A)文件**：复选框为「本次是否提交」选择态——取消勾选**不再 unstage / 退回未跟踪**，文件保持已跟踪/暂存，仅本次提交不包含（提交走 `git commit -- <paths>` 仅提交选中路径）。
- **目录与全选**：目录级、顶部全选/全不选同步该模型——取消时 M/D/R 真实 unstage，未跟踪文件取消选中、A 文件仅取消勾选（保持跟踪），任意层级都不会把已加入跟踪的文件退回未跟踪。
- **提交栏计数**：改为「待提交 N 个文件（含 M 未跟踪）」口径，按已暂存 − 取消勾选的 A + 选中未跟踪计算。

#### 视觉

- Git 变更文件列表字号整体放大（文件 / 目录名 11px→13px，增删行数与计数徽标同步上调），与 14px 文件图标比例更协调。

### 历史用量分析图表交互修复与加载缓存

- **图表悬浮稳定**：Token/费用趋势、模型用量排行等 ECharts 图表此前 series 颜色使用 CSS 变量（`var(--accent)` / `color-mix()`），悬浮进入 emphasis 状态时 ECharts 无法解析派生高亮色，导致折线/柱状整体消失。`EChart` 包装层新增颜色解析（隐藏探针元素 + `getComputedStyle` 把 `var()` / `color-mix()` 解析为具体 rgb），并用 `MutationObserver` 监听主题/调色板属性变更后重解析；趋势图各 series 关闭 emphasis，悬浮不再吞掉费用柱。
- **Token/费用趋势**：新增「缓存」折线（缓存命中 + 写入合并）；总 Token / 输入 / 输出 / 缓存改用固定可区分配色（避免部分主题下 accent≈success 撞色重复），费用柱改中性灰不与缓存撞色。
- **活跃时段分布**：改为响应式宽度（铺满容器、无横向滚动条）；改为单指标「消息」柱（会话与消息量级悬殊、非趋势关系，不再混在同一坐标轴），会话数移入光标 tooltip 与摘要；移除悬浮的选中描边框。
- **会话热力图**：短范围（≤14 天，如近 7 天）改为横向条形（按最大值归一化铺满、按活跃强度着色），避免 GitHub 式网格在短范围下大片空旷；30/90 天保留热力网格。
- **卡片尺寸统一**：项目排行 / 模型用量排行 / 来源对比 / 活跃时段四张卡片统一固定高度，内容溢出时内部滚动并套用全局滚动条样式。
- **加载提速（冷启动）**：历史会话索引此前为纯内存，每次启动后首个统计请求需全量解析全部 JSONL。新增 per-file 解析结果磁盘持久化（写入 appLocalData，带版本与指纹校验、临时文件 + rename 原子写），冷启动载入后仅重解析变更文件；删除会话时一并清理磁盘缓存。

### Git 变更面板增强（真实行数 / 实时监听 / 语法高亮 / 暂存提交）

#### 真实 diff 行数统计

- **修复每文件 +N/−M 恒为 0 的问题**：`git_get_changes` 此前对 diff 行数返回占位值 `(0, 0)`（`get_diff_stats_git2` 未实现），文件树虽已渲染增删数字却始终为 0。现以单次 `diff_tree_to_workdir_with_index`（含未跟踪、`context_lines(0)`）+ `foreach` 行回调，按路径累加真实新增/删除行数，替代原本逐文件多次 diff 的 N 次扫描。
- **面板顶部总增删聚合**：Git 变更面板摘要区新增整仓 `+X −Y` 汇总（绿/红，与终端配色一致）。
- **边界处理**：未跟踪文件计为 `+行数 −0`、删除文件计为 `+0 −行数`、二进制/纯模式变更为 0/0；空仓库 / unborn HEAD 与 diff 构造失败均优雅降级，不 panic。

#### fs-watcher 替代定时轮询

- **实时文件监听**：新增 `git_watcher` 桥接（基于 
otify` + 
otify-debouncer-mini`），监听当前项目目录，去抖 400ms 后向前端发 `git-changed` 事件；面板由事件驱动刷新，去掉原 4s 固定轮询与最长 4s 延迟。
- **精准监听范围**：监听工作区文件变化与 `.git/index`、`.git/HEAD`（覆盖编辑 / 暂存 / 提交 / 切分支），过滤 `.git/objects`、`.git/logs`、`*.lock` 等噪声。
- **降级兜底**：watcher 初始化失败（网络盘 / WSL 等 notify 不可用）时自动降级为 15s 慢轮询；保留失焦/隐藏不刷新、重新聚焦立即刷新一次。
- **生命周期与多窗口隔离**：单 watcher 绑定当前活动项目，切项目/关闭面板即释放；`git-changed` 事件携带 `projectPath`，各窗口按自身当前项目过滤，天然隔离。
- 新增 Tauri 命令 `git_watch_start` / `git_watch_stop`，前端不可信路径在后端做存在性校验。

#### Diff 语法高亮

- **diff 弹窗按语言高亮**：`DiffViewerModal` 接入 `react-diff-view` 原生支持的 refractor(Prism) tokenize，按文件扩展名启用语法高亮，token 高亮叠加在既有 +/− 行底色之上，行号、行选择与 hunk/行级回滚交互保持不变。
- **精选语言控体积**：`refractor/core` 按依赖顺序注册 22 种常见语言（js/jsx/ts/tsx/json/css/scss/html/md/bash/rust/python/yaml/toml/sql/go/java/c/cpp/ruby/diff 等）；未知语言或高亮失败时回退无高亮渲染，diff 始终可读。
- 新增 `src/components/git/diffHighlight.ts`（refractor 实例与语言探测），新增 Prism token 深色配色到 `diffViewer.css`，scoped 到 `.diff-viewer-container`。

#### 文件级暂存与面板内提交

- **暂存 / 取消暂存**：变更文件行新增暂存复选框（勾选 = `git add` 进暂存区，取消 = 移出），目录行三态复选框可批量暂存/取消整个目录；头部单个三态全选框（全选/部分/未选）一键全部暂存或取消。
- **面板内提交**：底部新增提交栏，填写信息后「提交 (N)」提交已暂存内容（支持 Ctrl/Cmd+Enter）；空信息或无暂存时禁用；空信息 / 无暂存 / 未配置 git 身份均有明确错误提示；支持仓库首个提交（unborn HEAD）。
- **未跟踪文件单独成组**：仿 JetBrains 将未跟踪（Unversioned）文件独立为「未跟踪文件」分组，已跟踪变更归入「改动」分组；两组折叠状态相互隔离（修复同名目录折叠串联）。
- **右键 Git 管控**：文件 / 目录行右键菜单新增「暂存（git add）/ 取消暂存」，与复选框等价；复选框 hover 提示明确标注 git add / 移出暂存区。
- **后端**：新增 `git_stage_file` / `git_unstage_file` / `git_stage_paths` / `git_unstage_paths` / `git_stage_all` / `git_unstage_all` / `git_commit` 命令（纯 libgit2，前端路径不可信校验，批量操作单次 index 写入避免刷新闪烁）。

### 历史用量分析 UI

- 历史用量分析面板按更轻量的 Apple 风格重构：KPI 改为图标化指标块，趋势、项目排行、模型排行、来源对比、热力图与会话列表统一为更克制的圆角区块与标题样式。
- Token / 费用趋势、模型排行、项目排行、来源对比统一使用主题派生色，移除图表中的高饱和硬编码紫、橙、蓝色，随当前主题自动适配。
- 热力图组件去除内部重复标题和外层重边框，改由父级区块提供统一标题；空态也收敛为轻量文案。
- 24 小时活跃分布图移除内部 C10 编号文案，柱形圆角与「会话 / 消息」配色改为主题 token，视觉与统计面板其他图表保持一致。

### ccusage 用量分析

- ccusage 用量分析面板同步接入图标化 KPI、峰值日摘要、Token 构成、趋势图、热点图、模型排行等轻量化样式，减少重卡片堆叠。
- ccusage 趋势、热点、模型排行和 tooltip 统一使用共享统计色板，峰值、费用、输入/输出/缓存等语义色与历史用量分析保持一致。
- 报告上下文、数据结构摘要等辅助信息改为低干扰边框与主题表面色，减少灰色块割裂感。

### 主题与交互细节

- 新增统计图表共享色板 `statsPalette.ts`，集中管理 Token 系列色、峰值色、费用填充色和图表 tooltip 样式。
- 修复显式使用主题背景类的 Mantine `Card` 在深色主题下仍落到默认灰底的问题。
- 侧边栏树节点文字色从 `on-surface-variant` 收敛到 `text-secondary`，提升与当前主题 token 的一致性。
- 禁用 WebView 默认右键菜单，避免空白区域弹出系统菜单；组件自定义右键菜单仍按现有逻辑工作。

## [V1.1.4] - 2026-06-18

### 侧边栏项目树多选与工具栏精简

- 移除项目树顶部操作栏与搜索框（「启动筛选 / 启动已选 / 清空」按钮与 Search 输入框，原 `SidebarSearch` 组件已删除）；多选项目的启动入口保留在项目右键菜单「启动已选 (N)」，多选功能不丢失。
- 多选新增 Windows 风格 Shift 连续范围选择：以最近一次非 Shift 选中项为锚点，Shift 单击按可见顺序选中整段区间（自动跳过已折叠分组下的子项）；`Ctrl`/`⌘` + `Shift` 在已有选择上叠加区间。
- 跨平台兼容 macOS：切换单项用 `Ctrl`(Win/Linux) 或 `Cmd`(Mac)，范围选择用 `Shift`；键盘空格选中也会同步更新锚点，便于随后用 Shift 扩展。

### 项目树图标与徽章

- 项目树前导图标改为 CLI 厂商品牌图标（复用 `VendorIcon`）：可识别厂商时以品牌图标作为项目图标，无法识别厂商时回退终端图标。
- 取消项目行前导的运行状态绿点（运行 / 退出 / 异常状态仍通过 `data-status` 属性保留供样式使用）。
- 移除项目名后重复的 CLI 徽标（图标已上移到前导位），避免同一厂商图标显示两次。
- 「项目树徽章」开关调整为仅控制供应商徽标、路径异常与分组数量；CLI 厂商图标作为项目图标常驻显示，不再受该开关控制，设置页开关说明同步更新。

### 供应商设置页修复

- 修复环境变量卡片中长变量名（如 `ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME`）与右上角复制按钮重叠的问题：`.prov-env-key` 增加 `overflow-wrap: anywhere` / `word-break: break-word` 允许长 key 换行，复制按钮加 `shrink-0` 固定不被压缩。

### 终端分屏输出修复

- 修复左右 / 上下分屏时，非聚焦一侧终端停止实时输出、需重新点击该侧才恢复刷新的问题。根因是输出渲染门控复用了「全局聚焦会话」判断：分屏下两个 pane 同时可见，却只有被聚焦的一个被判为活跃，另一侧的 PTY 输出被暂存进后台 ring buffer（点击激活才 flush）。
- 现将终端的实时输出渲染与尺寸自适应改由「在所属 pane 内可见」判定（新增 `isVisible`）驱动，键盘 / 光标 / 输入法仍跟随「全局聚焦」（`isActive`）；后台 Tab（`display:none`）的省渲染缓冲机制保持不变。

### 统计与计费口径

- 历史统计费用统一以「设置 → 模型价格」中的 `model_prices` 为唯一计费来源；删除或缺失模型价格后计入未定价，不再回退到后端硬编码价格。
- 历史 JSONL 中自带的显式 cost 不再覆盖本地模型价格计算，避免内部历史/实时统计与模型价格管理不一致。
- 统一 Token 缓存展示文案：将缓存读/Cache Read 收敛为「缓存命中」，将缓存写/Cache Creation 收敛为「缓存写入」。

### 界面一致性

- 终端 Tab 保留状态圆点与悬浮提示，移除标签上可见的「运行中 / 已完成 / 异常 / 待处理」状态文字，降低 Tab 宽度占用。
- 设置页外层分组容器从 Mantine `Card` 迁移为统一原生容器，背景、边框和圆角与「关于」区块保持一致。
- 全局可见滚动条统一为 Git/Diff 视图风格，并同步收敛 `.ui-thin-scroll` 与 xterm viewport 滚动条样式。

## [V1.1.3] - 2026-06-18

### 厂商品牌图标全面接入

- 新增 `VendorIcon` 组件（基于 `@lobehub/icons`），按名称推断厂商（claude / codex / openai / gemini 等）并渲染对应品牌图标。
- 铺开范围：新建/编辑项目的「CLI 工具」输入框、终端 Tab（含拖拽态）、项目树 CLI 徽标、模型构成图、实时统计与历史会话统计的「模型」行与「来源」徽章。
- 项目树 CLI 徽标从文字胶囊升级为品牌图标；无法识别厂商时回退原文字胶囊，保证未知工具仍有展示。

### 设置页苹果风重塑

- 「供应商」与「模型价格」两个设置页按苹果设计语言重构（大标题、留白、分层卡片）。

### Git 变更面板

- 统一变更状态配色，并为筛选条添加图标，与整体视觉对齐。

### 终端修复

- 修复搜狗输入法候选框固定在窗口左上角不跟随光标的问题。
- 恢复 Codex 终端回滚滚动条。

### 版本发布

- 应用版本同步升级到 1.1.3（npm、Cargo、Tauri 配置）。

## [V1.1.2] - 2026-06-17

### 模型价格设置

#### 核心功能

- **新增「模型价格」设置模块**：设置中心新增独立的「模型价格」页（位于「供应商」之后），集中管理各模型的 Input / Output / Cache Read / Cache Create 单价（单位统一为 USD / 1M tokens）。
- **识别本地模型**：一键扫描 `~/.claude/projects` 与 `~/.codex/sessions` 历史日志中的模型分布，自动列出本地实际使用过的模型，并高亮「缺失价格」的模型引导补全。
- **手动添加 / 编辑 / 删除**：支持手动新增模型定价、编辑既有价格、删除条目；删除采用统一风格的确认弹窗（替换原生 `window.confirm`，修复样式不统一与「取消仍删除」的问题）。
- **一键远程同步**：从 LiteLLM 与 OpenRouter 拉取官方定价，按「精确 → 大小写 → 去前缀尾段 → 规范化 → Jaccard/Levenshtein 模糊」分级匹配；精确/大小写命中自动应用，模糊命中进入候选区供确认。
- **候选批量应用**：同步后的候选可逐个确认，也可「全部应用候选」一键批量写入，避免逐条点击。

#### 费用统计接入

- **终端实时统计**：当前会话预估费用与今日费用改为优先读取本地模型价格表（前端缓存为权威源），不再依赖硬编码价格。
- **历史用量分析**：`history_get_stats` 费用计算优先使用前端推送的后端价格缓存，硬编码价格表降级为兜底；模型删除即视为「未定价」，计入 `unpriced_tokens`。
- **ccusage 用量分析**：保持使用 ccusage 工具自身估算，不接入本地价格表。

#### 技术实现

- **数据层**：新增 SQLite migration v11 建 `model_prices` 表（`model` 主键 + 四类单价 + `source`/`source_model_id`/`raw_json`/时间戳）；前端 `modelPricingStore` 负责 CRUD、种子初始化与候选应用，DB 为唯一权威源。
- **前后端桥接**：前端启动/变更时通过 `model_prices_set_cache` 把价格推送到后端内存缓存（`OnceLock<RwLock<HashMap>>`），后端费用计算读缓存，避免后端猜测 DB 落盘路径。
- **远程同步命令**：新增 `model_prices_sync`（`reqwest` 拉取 + per-token×1e6 换算 + 分级匹配 + 候选评分），新增 `model_pricing` 命令模块。
- **复用归一化**：「识别本地模型」复用 `historyStore` 的 
ormalizeStats` 兜底 snake/camel 与缺失字段，修复直接读原始返回导致的 `undefined.map` 报错。

### 终端侧边面板（实时统计 / Git 变更）

#### 统一侧边面板与合并开关

- **合并为单个 Tab 面板**：实时统计与 Git 变更默认合并为终端右侧的单一侧边面板，顶部 Tab 切换，避免两个 290px 面板同时挤占终端空间；工具栏「统计」「Git 变更」按钮分别定位到对应 Tab，再次点击关闭。
- **新增合并开关**：设置 →「通用 - 侧栏与行为」新增「合并实时统计与 Git 变更面板」开关（默认开启），持久化字段 `terminalSidePanelMerged`；关闭后两者恢复为独立面板，可同时并排显示，满足需要同时查看两个窗口的用户。
- **面板宽度可调**：合并模式侧边面板左缘可拖拽调整宽度（220–500px，rAF 节流，松手持久化到本地）。

#### Git 变更面板增强

- **文件树一键展开/收起**：Git 变更面板头部新增「展开 / 收起」按钮，对整棵文件树批量全部展开或全部折叠。
- **滚动条样式统一**：Git 变更列表滚动条改用与实时统计一致的细滚动条样式（`ui-thin-scroll`，6px、半透明、hover 加深），消除两面板滚动条视觉差异。

#### 响应式修复

- **修复窗口缩小时右侧面板覆盖终端**：非合并模式下两个固定宽度面板会在窄窗口挤压主终端区域；恢复响应式约束——窗口 < 1100px 时打开一个面板自动收起另一个、并在窗口缩小时通过 resize 监听被动收起 Git 面板（优先保留实时统计），保证终端区域始终可用。

## [V1.1.1] - 2026-06-17

### Git 变更面板回滚与 Diff 体验增强

- **新增文件级回滚**：Git 变更面板支持对已跟踪文件执行单文件回滚与全部已跟踪改动回滚；未跟踪文件保持只展示不删除，避免误删新文件。
- **新增 Hunk / 行级回滚**：Diff 弹窗支持回滚单个变更块，并可通过点击行号选择新增/删除行后仅回滚选中行；后端基于反向 patch 执行并在正式应用前 dry-run 校验，工作区变化导致 patch 冲突时提示刷新重试。
- **后端路径安全校验**：新增 Git 回滚 Tauri commands，统一校验前端传入的仓库相对路径，拒绝空路径、父级逃逸与绝对路径。
- **Diff 深色视觉统一**：Diff 弹窗改为终端监控风格深色配色，新增回滚操作入口、选中行操作条与回滚失败提示。
- **Git 面板静默刷新**：Git 变更面板在窗口聚焦且可见时定时静默刷新，避免频繁 loading 闪烁；失焦或页面隐藏时自动暂停。
- **侧边面板层级修复**：实时统计与 Git 变更面板补充局部层级，避免弹窗/确认框层级互相遮挡。

### 终端侧边面板响应式优化

- **滚动条优化**：实时统计与 Git 变更面板应用细滚动条样式（`ui-thin-scroll`），宽度从标准 16px 降为 6px，半透明背景 + hover 加深，视觉上更融入暗色终端背景，消除小窗口时的突兀感。
- **智能面板收起**：窗口宽度 < 1100px 时，自动确保最多只显示一个侧边面板，避免两个 290px 面板同时打开时挤压主终端区域导致内容错乱；打开面板时主动检查宽度，窗口缩小时通过 resize 监听器被动触发，优先保留实时统计面板。

### 供应商模块 UI 重构（Editorial 风格）

- **统一 Editorial Analyst 设计语言**：供应商设置页与切换弹窗全面重构，对齐 `docs/UI/` 参考设计的编辑式风格（大标题、色调分层、左强调条选中态、柔粉高亮），同时所有颜色映射到系统主题 token（`var(--primary)` / `var(--surface-*)`），确保 18 套主题（9 亮 + 9 暗）与暗色模式下可用。
- **新增 `ProviderRow` 共享组件**（`src/components/provider/ProviderRow.tsx`）：抽取供应商列表行组件，供设置页列表与切换弹窗复用；选中态采用 6px 左侧 primary 强调条 + 柔粉底（`primary 10%` mix）+ 24px 大圆角 + 柔光 shadow；双行布局（18px 大名称 + 10px 大写副标）；支持 `customSubtitle` / `customTrailing` 扩展槽位；右侧徽章/图标与名称之间保持 16px 间距。
- **Pill-Tab 筛选栏**：顶部 appType 筛选从 Mantine `SegmentedControl` 改为自实现 pill-tab 容器（`surface-container-low` 底 + `rounded-2xl`），选中项柔粉底（`primary 18%` mix）+ 柔光 shadow，未选中 hover 半透明底。
- **列表间距优化**：列表行之间纵向间距从 4px 调整为 10px（`space-y-2.5`），避免贴太近；ProviderRow 内横向间距 16px（`gap-4`）。
- **详情面板 Hero 头**：大标题（32px）+ 径向渐变柔光；环境变量卡片网格布局 + hover 效果；自定义 Tab 系统（`.prov-tab`）底部下划线高亮。
- **徽章降饱和**：移除多彩药丸（green/blue/red），统一为单色 primary-mix 风格（"全局当前"/"ACTIVE" 用 primary 强调色），仅"配置解析失败"保留 danger 语义色。
- **移除硬编码颜色**：清除残留的 `accent`/`#b5044d`/`#2a6676` 硬编码，全部改用 `color-mix(in srgb, var(--primary) X%, ...)`，保证主题切换可用。

### 侧边栏右键菜单智能定位

- **修复窗口较小时右键菜单底部按钮被遮挡**：项目树右键菜单原先用写死的 `window.innerHeight - 220` 钳制位置，菜单条目较多（项目菜单约 10 项）时实际高度远超该值，底部按钮（如「修改」）仍会溢出视口被遮挡。
- **改为按真实尺寸智能翻转定位**：菜单渲染后用 `getBoundingClientRect()` 测量实际宽高，下方空间不足时以光标为锚翻到上方、右侧空间不足时翻到左侧，再以 8px 视口边距做钳制兜底，确保菜单始终完整可见、不溢出视口。
- **消除定位闪烁**：用 `useLayoutEffect` 在浏览器绘制前完成测量与定位，测量阶段菜单 `visibility: hidden`，避免「先错位再跳正」的视觉跳动。

## [V1.1.0] - 2026-06-16

### 深色主题与统计面板视觉优化

- **新增「终端监控绿」暗色配色**：移除 Nord Night，新增碳黑 + 荧光绿配色（呼应 Git 变更 / 实时统计面板的 btop 风格）；存量已选 Nord Night 的配置启动时自动迁移；终端「跟随应用配色」时映射到 Carbonfox 碳黑系主题。
- **修复设置页卡片在纯黑背景下塌陷**：终端监控绿背景接近纯黑，卡片/弹层因「比背景更暗」的桥接规则糊成一片；针对该配色覆盖 `--surface-container-lowest`，让卡片正常浮起、层次清晰。
- **实时统计 / Git 变更面板去灰**：调整 `TERM` 色板（卡片、数据块、轨道更沉，边框与文字提对比），数据块（消息数 / 会话时长）改为「深底 + 细边框」消除浮起的灰补丁，整体减弱灰扑扑感。

### 终端工具栏按钮自定义排序

#### 核心功能

- **工具栏按钮拖拽排序**：终端标签栏右侧工具栏的所有按钮（新建、Templates、历史命令、全屏、会话历史、Git 变更、统计）支持拖拽调整显示顺序，按用户偏好自由排列。
- **拖拽视觉反馈**：拖动中按钮半透明（`opacity: 0.4`）、DragOverlay 跟随鼠标、插入位置指示器、光标变为 `grabbing`，与现有终端标签拖拽体验保持一致。
- **激活距离阈值**：5px 激活距离有效区分点击与拖动，避免误触。
- **持久化配置**：按钮顺序保存到本地设置（`terminalToolbarOrder` 字段），应用重启后保持用户自定义顺序。

#### 统计按钮显隐控制

- **新增统计按钮开关**：设置页面「通用设置 - 工具栏」区块新增「统计」显隐开关（默认显示），用户可按需隐藏统计按钮。
- **统一管理**：所有工具栏按钮（除「新建」外）现在都支持显隐控制 + 拖拽排序，数据模型统一。

#### 会话历史图标优化

- **自定义图标**：会话历史按钮图标从 `Search` 替换为自定义 `ListClockIcon`（列表 + 时钟组合），语义更贴近"历史记录"，尺寸优化为 20px。

#### 技术实现

- **数据层**：`settingsStore.ts` 新增 `terminalToolbarOrder: string[]` 字段（默认 `["new", "templates", "commandHistory", "fullscreen", "sessionHistory", "gitChanges", "stats"]`）、`TerminalToolbarVisibilitySettings.stats: boolean`（默认 `true`）、`sidebarToolbarVisibility` 与 `migrateTerminalToolbarOrder` 迁移函数。
- **UI 层**：`TerminalTabs.tsx` 使用 `@dnd-kit/sortable` 实现工具栏按钮拖拽排序（独立 `DndContext`，不与终端标签拖拽冲突）、按 `terminalToolbarOrder` 顺序渲染、统计按钮接入 `visibility.stats` 条件渲染。
- **设置页**：`GeneralSettingsPage.tsx` 新增「统计」开关，保持设置页职责单一（仅管理显隐，排序在工具栏操作）。
- **图标组件**：新增 `src/components/ListClockIcon.tsx` 自定义 SVG 图标组件，兼容 lucide API（支持 `size` 属性）。

#### 代码质量

- TypeScript 类型检查通过，所有字段类型安全。
- 迁移函数处理边界场景（过滤无效 key、补全缺失 key、兼容旧配置）。
- 拖拽实现复用现有模式（与终端标签拖拽保持一致）。

### Git 变更面板

#### 核心功能

- **终端工具栏新增「Git 变更」按钮**：在内置终端工具栏新增 Git 变更入口，打开侧边栏式 Git 变更面板，按当前终端 Tab 的项目路径展示工作区变更。
- **文件类型彩色图标**：变更文件按类型显示对应的彩色图标，树形结构展示，便于快速识别。
- **融入工具栏拖拽排序**：Git 变更按钮纳入 `terminalToolbarOrder` 拖拽排序体系，默认位于「会话历史」与「统计」之间，可与其它工具栏按钮一起自由排序。

#### Diff 解析修复

- **修复 diff 显示问题**：修正 Git 变更面板中部分 diff 内容无法正常显示的问题。
- **修复 diff 格式不完整导致解析失败**：放宽 diff 解析容错，避免格式不完整时整体解析失败。

### 侧边栏工具栏显隐控制

- **新增侧边栏工具栏显隐设置**：新增 `sidebarToolbarVisibility`（统计 / Git 变更）配置，可分别控制侧边栏对应入口的显示，配置持久化。

### 终端中文输入法修复（Claude Code / Codex）

- **修复 Claude Code 输入法候选框不跟随光标**：候选框正确锚定到当前输入行并跟随光标移动。
- **修复 Codex 输入法候选框固定在底部不跟随光标**：修正 Codex 流式重绘时候选框被固定在底部、不随光标移动的问题。

## [V1.0.9] - 2026-06-16

### 设置 - 供应商页全面优化

#### 核心体验改善（P0）

- **空态引导卡片**：数据库未连接时显示引导卡片，包含 cc-switch 作用说明、官网链接和三步使用指南（安装 → 配置 → 刷新），降低首次使用门槛。
- **数据库路径卡片优化**：顶部新增连接状态徽标（绿色"已连接" / 灰色"未连接"），路径展示使用独立代码块背景区分，按钮文案优化为"使用默认路径"，布局更清晰。
- **详情面板增强**：
  - 新增可复用 `CopyButton` 组件，BASE_URL 和所有环境变量行右侧添加一键复制按钮，点击复制成功后显示 toast 提示。
  - `configParseError` 供应商在详情面板顶部显示红色边框错误说明块，明确告知配置解析失败、env 数据可能不完整。
- **错误提示优化**：数据库读取失败时使用红色边框 + AlertTriangle 图标的醒目样式，替代原有纯文本提示。

#### 交互与性能提升（P1）

- **列表布局响应式**：供应商列表宽度从固定 360px 改为响应式 `min-w-[280px] max-w-[400px] w-[30%]`，宽屏下空间利用更合理；列表项 padding 和间距收紧（`px-3 py-2.5` → `px-2.5 py-2`，`space-y-1.5` → `space-y-1`），一屏可显示更多供应商。
- **搜索范围扩展**：搜索从 4 个字段扩展到 6 个（名称、BASE_URL、分类、模型、官网、备注），用户可按官网 URL 或备注关键词搜索；无结果时提示已搜索的所有字段范围。
- **性能优化预分组**：新增 `providersByType` memo 按 app_type 预分组供应商，`visibleProviders` 从预分组结果筛选，避免每次切换类型或搜索时重复 filter 全量数据，提升大数据集下的响应速度。

#### 锦上添花（P2）

- **刷新成功反馈**：点击"刷新"按钮成功后显示 toast 提示"已刷新，共 X 个供应商"，页面初始加载不显示 toast，避免干扰；通过 `showToast` 可选参数区分手动刷新与自动加载。
- **供应商数量提示**：筛选器下方显示"共 X 个供应商"，用户清楚当前筛选结果数量。
- **环境变量折叠显示**：环境变量 >5 个时默认只显示前 5 个 + "展开全部（还有 N 个）"按钮，展开后显示全部并提供"收起"按钮；切换供应商时折叠状态自动重置，保持界面简洁。

#### 代码质量

- 新增可复用组件：`CopyButton`（统一复制交互）、`EmptyStateGuideCard`（首次使用引导）
- TypeScript 类型检查通过，所有 hooks 依赖数组正确，边界情况处理完善
- 代码规范审查通过，无未使用导入、无 console.log 残留

### 设置 - 供应商配置展示增强

#### 多 app_type 配置解析

- **Codex / 多供应商类型解析支持**：供应商配置解析从硬编码 `ANTHROPIC_*` 改用通配符匹配（`*_BASE_URL` / `*_API_BASE` / `*_ENDPOINT` 识别 BASE_URL，`*_MODEL` 识别模型），自动支持 `OPENAI_*`（Codex）、`GOOGLE_*`（Gemini）、`DEEPSEEK_*` 等任意前缀，解决 Codex 等非 Claude 供应商 BASE_URL 与模型显示空白的问题。

#### 通用配置读取与合并

- **读取 cc-switch 通用配置**：新增 `ccswitch_list_common_configs` 命令，从 cc-switch `settings` 表读取 `common_config_{app_type}`（如 `common_config_claude` / `common_config_codex` / `common_config_gemini` 等）通用配置；表不存在时优雅降级返回空列表。
- **供应商详情完整配置展示**：详情面板新增配置 Tabs，按"完整配置 → 供应商配置 → 通用配置"顺序展示，默认显示完整配置：
  - **完整配置**：通用配置打底 + 供应商配置深度合并（供应商优先覆盖），即该供应商实际生效的完整配置。
  - **供应商配置**：供应商自身的原始 `settings_config`。
  - **通用配置**：当前 app_type 对应的 `common_config_{app_type}`，仅当匹配到时显示该 Tab。

#### JSON 代码块美化

- **语法高亮代码块**：新增 `JsonCodeBlock` 组件，配置 JSON 以深色背景（`#1e1e1e`，类 VSCode Dark）+ 语法高亮（键名蓝 / 字符串橙 / 数字绿 / 布尔与 null 浅蓝）+ 圆角边框展示；纯 CSS 实现无第三方依赖，渲染前对 HTML 转义防注入。
- 每个 Tab 提供独立复制按钮，可一键复制对应配置 JSON。

#### 代码质量

- 后端 `parse_settings_config` 改用后缀通配，保留 Claude 供应商兼容；新增 `deepMerge` 前端深度合并工具。
- Rust `cargo check` 与全部测试通过，TypeScript 类型检查通过。

### 终端 - 跨平台默认 Shell 识别

#### 核心改进

- **按操作系统区分 Shell 选项**：新建/编辑终端及设置中心的"默认 Shell"现根据运行平台动态展示可选项——Windows（PowerShell / CMD / PowerShell Core / WSL / Git Bash / Bash）、macOS（Zsh / Bash / Fish / Sh）、Linux（Bash / Zsh / Fish / Sh），不再硬编码 Windows 专属终端。
- **平台默认值**：新建终端时按系统自动选择默认 Shell（macOS → zsh，Linux → bash，Windows → powershell）；用户从未设置过"默认 Shell"时，设置项也按平台初始化，避免在 mac/linux 上残留 `powershell.exe`。
- **跨平台配置兼容**：编辑在其它系统创建的终端时，若其 Shell 在当前平台不可用，下拉框保留为"（当前自定义）"选项，不丢失原配置。

#### 详细实现

- 后端（Rust）：
  - 新增 `get_os_platform` 命令返回当前平台（`windows` / `macos` / `linux` / `unknown`）。
  - `PtyManager::resolve_shell` 与外部终端 `shell_exe` 增加 `zsh` / `fish` / `sh` 支持；`bash` 与默认分支用 `cfg!(target_os)` 区分平台（Windows 用 `bash.exe` / `powershell.exe`，Unix 回退用户登录 Shell `$SHELL`，再回退 macOS=zsh / 其它=bash）。
- 前端（TS/React）：
  - `ShellKey` 扩展 Unix Shell；
ormalizeShellKey` 支持识别 `zsh` / `fish` / `sh` 及其路径与 `.exe` 变体。
  - 新增 `getOsPlatform`、`getDefaultShellForPlatform`、`defaultShellForOs` 辅助与 `getShellOptions(os)` 平台选项映射。
  - `ConfigModal`、`ThemeSettingsPage`、`settingsStore` 接入平台检测。

#### 代码质量

- 后端跨平台分支统一改用 `cfg!()` 宏，使 macOS/Linux 代码路径也在 Windows 上参与类型检查（无 mac/linux 环境亦可验证）。
- TypeScript 类型检查与 `cargo check` 均通过。

### 版本发布

- 应用版本同步升级到 1.0.9（npm、Cargo、Tauri 配置）。

## [V1.0.8] - 2026-06-16

### Git 分支查询优化

- **改用 libgit2 库读取 Git 分支**：新增 `git2` 依赖，`get_current_git_branch` 命令改用 libgit2 直接查询仓库状态，避免文件 I/O 触发 Windows 安全软件（如火绒、360）的进程监控弹窗；libgit2 是 Git 官方认证库，被安全软件白名单信任，且内部有缓存，性能优于直接读文件。

### Hook 设置页 UI 升级

- **Hook 状态卡片视图**：会话启动、运行中、待审批、完成/异常等 Hook 状态改为独立卡片展示，带图标与安装状态徽章，视觉层次更清晰。
- **配置路径折叠面板**：Claude 和 Codex 的配置目录、hooks 目录、配置文件等路径信息改为可折叠展示，减少页面初始展示高度。
- **路径复制按钮**：每个配置路径行增加复制按钮，一键复制到剪贴板（带 2 秒反馈动画）。
- **安装说明折叠面板**：安装内容、删除时保留项、注意事项等说明文档改为可折叠的独立面板，按需查看。
- **路径行图标增强**：目录、配置文件等路径根据类型显示对应图标（Folder / FileCode），提升识别度。

### 版本发布

- 应用版本同步升级到 1.0.8（npm、Cargo、Tauri 配置）。

## [V1.0.7] - 2026-06-15

### 终端实时统计面板

- **新增 SessionStart Hook**：Claude / Codex 在会话启动 / 恢复时即回传 sessionId 并绑定到对应终端 Tab（不改变 Tab 运行状态），实时统计面板无需先发送一条指令即可填充会话数据；Hook 设置页同步新增「会话启动 Hook（SessionStart）」安装状态检查项，重新安装一次 Hook 即可补写该条目。
- **会话级卡片按 sessionId ↔ tabId 严格绑定门控**：Token 用量 / Token 趋势 / 模型与上下文 / 工具与扩展 4 张卡片，仅当加载到的会话 `session_id` 与当前终端 Hook 回传的 `cliSessionId` 一致时才展示真实数据，彻底解决同一项目下多个 Claude / Codex 终端（多窗口）实时统计互相串显的问题。
- **未绑定会话时保留卡片骨架**：未收到 Hook 回调或会话未匹配时，4 张卡片保留图形骨架、数据置空（Donut 灰圈、$0.00、「暂无趋势数据」、模型与上下文「—」、「暂无工具调用」），不再以提示文案占位；会话信息卡的消息数 / 时长 / 角色分布同步置 0，项目 / 路径 / 分支 / 来源徽章仍如实展示。
- **实时统计显示项目当前 Git 分支**：新增 `get_current_git_branch` 命令，按当前终端项目路径读取并展示其 Git 分支。
- 实时统计面板的项目与路径增加图标，路径支持双击在资源管理器中打开。

### 设置

- 「通用设置 - 工具栏」新增「统计」按钮显隐开关（默认开启），可隐藏终端标签栏右侧的实时统计入口；配置持久化，下次启动生效。

### 终端中文输入法修复

- 彻底修复 Claude Code / Codex 流式重绘导致中文输入法候选框漂移：放弃一切依赖 TUI 硬件光标的方案，改用纯结构识别——从屏幕底部向上定位 `> ` 输入首行，再以其下方第一条横线（`─`）作为输入框下边框，将候选框锚定到框内当前输入行；覆盖空框 / 单行 / 多行场景，多行输入时候选框正确跟随到当前行，仅「普通 shell 单行且硬件光标恰在输入行」时才使用精确光标。

### 版本发布

- 应用版本同步升级到 1.0.7（npm、Cargo、Tauri 配置）。

## [V1.0.6] - 2026-06-15

### 终端标签菜单

- 内置终端 Tab 右键菜单在「新建终端」下方新增「复制」，可按当前 Tab 的项目、路径、Shell、环境变量、启动命令和标题快速创建同配置的新终端。

关联：#35

### Codex Hook 安装防护

- 修复 Codex 未识别/未选择有效配置目录时仍可安装 Hook 的问题，避免应用在用户未确认安装位置时自动创建或写入 `~/.codex`。
- Hook 设置页中「安装 Codex Hook」按钮在目录缺失（`directoryMissing`）状态下禁用，与 Claude 安装入口保持一致。
- 后端 `hook_settings_install_codex` 安装命令不再自动创建默认 `~/.codex`；未识别/未选择有效 Codex 配置目录时返回明确错误，要求先选择 Codex 配置目录。
- 补充后端回归测试，覆盖目录缺失与用户选择目录不存在等场景，锁定安装入口不自动创建默认目录的行为。

### 终端创建性能优化与 Hook 环境注入改进

- **默认关闭通用 Shell 运行监控**：`shellRuntimeMonitoringEnabled` 默认值改为 `false`，显著改善 PowerShell/pwsh 新建终端时的 prompt 出现速度；用户可在设置页手动启用，文案明确告知”默认关闭；开启后略微增加启动耗时”。
- **Hook 环境注入增加安装状态判断**：后端 `pty_create` 新增 `hook_env_enabled` 可选参数（默认 false），前端在创建 Claude/Codex 终端时先查询 `hook_settings_get_status`，仅当对应工具 Hook 状态为 `installed` 时才注入 `CLI_MANAGER_NOTIFY_*` 等环境变量；空终端和未安装 Hook 的项目按普通 shell 处理，避免无意义的环境变量注入。
- **实时统计入口增加 Hook 安装提示**：侧边栏”历史用量统计”与内部终端工具栏”统计”按钮在点击时判断，启用实时统计模式但 Claude/Codex Hook 都未安装时弹出 toast 提示并引导去 Hook 设置页，避免面板打开后无数据可用。

### 历史用量分析

- 单日（”日”）统计改为按 24 小时聚合：Token / 费用趋势横轴展开为 0-23 小时，会话热力图改为 24 个小时格子，点击小时格子可下钻查看该小时会话；周/月/年/自定义多日范围维持按天行为。
- “周”视图口径调整为「最近 7 天（含今天）」，不再按 ISO 自然周（周一到周日）统计。

### 终端实时统计面板

- 会话绑定修复：实时统计优先按当前终端对应的 Claude / Codex CLI 会话 ID 拉取数据，命中不到不再回退项目最近会话，解决同项目多个终端互相串显另一个窗口数据的问题；尚未识别到会话 ID（新开 / 未发首条指令）时显示「等待会话识别」空态。
- Codex Token 趋势：后端暴露 `token_count` 增量趋势点，趋势卡片可展示多次增量；仅 0 或 1 个点时显示明确空态。
- 模型上下文上限修复：优先使用历史日志中的精确 `context_window`，回退映射修正为 Claude Fable 5 / Opus 4.8 / 4.7 / 4.6 / Sonnet 4.6 = 1M、Haiku 4.5 = 200K；未知模型仍显示「—」不猜测。
- 工具与扩展明细：修复 Codex MCP 调用识别（`function_call.namespace` / `mcp_tool_call_end.invocation.server` 形态），「工具与扩展」卡片可正确显示 MCP 服务名与调用次数，避免与开始行重复计数。
- 相对时间走字：终端空闲、统计数据不变时，面板头部相对时间每 30s 驱动重算，从「刚刚」正常走字到「N 分钟前」。

### 终端中文输入法修复

- 反转 IME 候选框锚点信任顺序：从「先信硬件光标」改为「先信输入框结构」。从屏幕底部向上扫描结构化输入行（`│ > … │`）作为锚点，免疫 Claude Code / Codex 流式重绘时把硬件光标甩到 spinner / 状态 / 尾行导致的候选框漂移；删除静默光标采样、写入时间戳等不可靠回退分支。

### 版本发布

- 应用版本同步升级到 1.0.6（npm、Cargo、Tauri 配置）。

## [V1.0.5] - 2026-06-12

### 终端状态通知准确性优化

- Shell 状态检测升级为标准 OSC 133 shell integration：`command_started` 改由 shell 在命令真正执行时发出（C 序列），不再依赖前端"猜回车"，历史命令（↑+回车）、多行输入、TUI 内回车不再误判。
- PowerShell/pwsh 注入脚本用 history id 判断是否真的执行了命令：空回车 / prompt 处 Ctrl+C 发不带 exit code 的 `D`，不再误报"已完成"。
- 前端 OSC 解析重写：支持 OSC 133 / 633（VS Code）/ 777（私有）三种序列、BEL 与 ST 两种终止符、跨 chunk 前缀缓冲；用户使用 oh-my-posh、VS Code shell integration 等自带集成时状态监控不再失效。
- Shell 覆盖扩展：Git Bash 经 rcfile 注入（PROMPT_COMMAND + PS0）、cmd 经 PROMPT 环境变量注入 133 标记（cmd 无 exit code，不区分成功/失败）；WSL 与 System32 bash 启动器不主动注入，但可识别用户自带的 shell integration 序列。
- Claude `Notification` hook 增加 matcher 细分：仅 `permission_prompt`（等待审批）与 `idle_prompt`（等待输入）会把 Tab 置为 attention，`auth_success` 等不再干扰。
- hook running 状态增加 30 分钟超时回退：`Stop` 事件丢失（脚本失败、bridge 不可达）时 Tab 不再永久停留"运行中"。
- hook 事件按 timestamp 丢弃乱序旧事件（如 `Stop` 之后才迟到的 `UserPromptSubmit`）。
- hook 上报脚本改用 `curl.exe` 优先（失败回退 `Invoke-RestMethod`），hook 命令加 `-NoProfile`，显著降低每次事件的延迟；安装 hook 时自动清理旧版本注册条目（需在设置页重新安装一次 hook 以生效）。

### 分析看板与用量统计

- 分析看板改造为 ccusage 风格：支持全部 / 日 / 周 / 月 / 年 / 自定义时间范围筛选，并显示最近刷新时间、当前统计范围与加载骨架屏。
- 后端历史统计扩展 Token 口径：新增 cache read / cache creation、费用估算、未定价 Token、模型级用量聚合，并同步到项目排行、模型排行、来源分布、日趋势与热力图数据。
- 新增模型价格匹配与费用估算逻辑，支持 Claude、OpenAI GPT / o 系列常见模型，并保留显式 cost 字段优先策略。
- Codex 历史项目归属改为优先读取 session metadata 中的 cwd，避免按 `sessions/yyyy/mm/dd` 路径错误归类；相关扫描结果增加缓存。
- 统计查询范围从 180 天扩展到 366 天，并将历史文件 / 索引缓存 TTL 调整为 60 秒，减少分析看板频繁扫描开销。

### 历史会话统计面板

- 历史会话详情新增右侧「统计」面板，可查看会话项目、路径、分支、Token 构成、估算费用、模型信息、上下文使用、工具/扩展调用与当天项目会话数。
- 历史消息解析新增 input / output / cache creation / cache read Token 字段，前端类型与 Store 归一化逻辑同步扩展。

### 终端实时统计面板

- 终端工具栏新增「统计」面板，按当前 Tab 的项目路径与 CLI 来源自动拉取最近一次会话，复用 Token 构成、费用估算、模型上下文、工具调用与今日项目用量卡片。
- 最近会话轮询按 `file_path` / `updated_at` 跳过未变化的 jsonl 重解析，支持手动刷新，并在切换 Tab、项目或 CLI 来源时清空旧数据避免串项目。

### 终端输入修复

- IME composition 锚点增加静默光标采样、TUI 边框输入行识别与更多提示符支持，减少 Claude / Codex 重绘时候选框错误锚到尾行。

### 版本发布

- 应用版本同步升级到 1.0.5（npm、Cargo、Tauri 配置）。

### 云同步自定义远程目录

- WebDAV 配置新增「远程目录」输入框，支持自定义云端存储根目录（默认 `cli-manager`），设备快照子结构 `devices/{device}.json` 保持不变。
- 远程目录支持多级路径（如 `backups/cli-mgr`），后端自动递归创建所有父目录，首次上传时自动建立完整路径结构。
- 新增 `sanitize_remote_dir` 字符串层安全校验：去除前后 `/`、统一分隔符、剔除 `..` / `.` 段避免父目录逃逸，空值回退默认 `cli-manager`。
- 修复部分 WebDAV 服务器（如坚果云）在父目录不存在时返回 409 Conflict 的兼容性问题：`download` / `list_device_snapshots` / `getPreview` 将 409 与 404 同等处理为"文件不存在"。
- 切换远程目录等于切换云端命名空间，由用户重新上传/下载（UI 说明文字已提示），不自动迁移已有远端数据。
- 单元测试覆盖 sanitize 逻辑（接受合法路径、拒绝/规整 `..`/`\`/前导 `/`、空值回退默认）。

关联：#31

## [V1.0.4] - 2026-06-12

### 终端回滚行数配置

- 设置页新增「终端回滚行数」配置项：支持 1000-50000 行范围调整（默认 5000），提供数值输入框与滑块双重控制。
- 配置项附带说明 Tooltip：明确内存占用与多终端影响，以及 Codex TUI 限制下的实际效果。
- 终端组件支持热更新回滚行数：修改设置后无需重启应用或重建终端，立即生效于所有终端会话。

### IME 输入锚点冻结增强

- 修复 IME 输入时光标锚点跟随 TUI 重绘（非输入光标）漂移的问题：扩展提示符识别规则支持 Codex `›` 提示符，增强锚点回退逻辑。
- 新增 xterm `render` 事件监听：TUI 重绘后重新应用冻结的 composition 锚点位置，防止 xterm 自身 `CompositionHelper` 按实时光标重写 `.composition-view` 与 `.xterm-helper-textarea` 位置。
- 更新前端组件规范文档：放宽 TUI 重绘场景描述，明确不局限于 Claude Code `/compact`，并补充提示符识别与 render 事件处理要求。

### 终端超链接体验

- 终端 OSC 8 超链接改为系统默认浏览器打开：接管 xterm 默认 `window.open` 行为（Tauri webview 会拦截为"是否导航"确认框），仅放行 `http/https` 协议，避免恶意 scheme。

## [V1.0.3] - 2026-06-12

### cc-switch 供应商集成

- 设置新增「供应商」页：只读解析 cc-switch 数据库（默认 `~/.cc-switch/cc-switch.db`，可手动选择 .db 文件），按 app_type 分类展示供应商；密钥在 Rust 侧脱敏，明文 token 不进入 WebView。
- 供应商页采用主从布局：左侧供应商列表，右侧详情面板（BASE_URL、模型、备注、环境变量），默认选中第一个，宽屏不再大片留白。
- claude 项目右键菜单新增「切换供应商」：将所选供应商的 env 写入项目 `.claude/settings.json`，先清理 env 中所有 `ANTHROPIC_` 前缀的遗留 key 再全量写入；用户自有的非 `ANTHROPIC_` 变量与 hooks/permissions 等顶层字段原样保留；写盘走临时文件 + rename 原子替换，损坏 JSON 时拒绝写入并报错。
- 切换弹层支持「跟随全局供应商」：一键删除项目级 env 配置恢复跟随全局；env 删空时连同 `settings.json` 文件一并删除（保留 `.claude/` 目录）。
- 切换弹层显示当前生效状态：无项目级覆盖时标记跟随全局并显示全局当前供应商名；探测到 `settings.local.json` 配置了 `ANTHROPIC_*`（优先级更高会覆盖切换结果）时显示警告。
- 项目树为有项目级供应商覆盖的 claude 项目显示独立徽标（网络拓扑图标 + 供应商名），样式区别于 claude/codex/gemini 的 CLI 工具徽章，尊重「项目树徽标」开关；切换/恢复后即时刷新。
- 切换弹层列表改用细滚动条样式，消除右侧留白。

## [V1.0.2] - 2026-06-10

### 设置体验

- 通用设置新增「应用字体大小」控制，支持调整除内置终端外的整体界面字号，并持久化到本地设置。
- 应用字号同步到 Tailwind 与 Mantine 字号变量，避免设置弹窗懒加载 Mantine 样式后把界面字号回退到默认 16px。

## [V1.0.1] - 2026-06-10

### 终端中文输入法修复

- 修复内置终端在中文输入法下输入中文符号时需要输入两次才能进入终端的问题：非 composition 状态下的 `.xterm-helper-textarea` 继续保持离屏钉住，但最小尺寸从 `0x0` 调整为 `1x1`，避免 IME 的标点输入首次提交被吞掉。
- 修复内置终端偶发的中文输入法候选框错位问题：当真实输入光标位于上方 prompt 行、底部未识别到稳定输入 prompt 时，不再把 `.composition-view` / `.xterm-helper-textarea` 强制锚到底部，而是回退到 xterm 当前光标位置。
- 保留高频 TUI / `/compact` 场景下的底部 prompt 纠偏逻辑：只有明确识别到底部真实 prompt 时才覆盖到稳定底部输入行，避免候选框跟随 progress cursor 乱跳。
- 同步更新前端终端组件规范，明确 helper textarea 在非 composition 状态下应保持离屏但可测量，并明确 IME composition 锚点 fallback 规则。

### Windows 后台进程闪窗修复

- 修复打开 / 刷新 ccusage 统计面板时连续弹出多个 CMD 窗口一闪而过的问题：Rust 端静默执行 bun / bunx / npm 时未设置 `CREATE_NO_WINDOW`，GUI 进程每次 spawn 都会创建控制台窗口。
- 修复新建 Git Bash 终端时偶发闪窗：Git Bash 路径解析 fallback 到注册表查询（`reg query`）同样改为静默执行。
- 新增 `silent_command` helper（`shell_resolver.rs`），后续所有静默子进程统一复用；外部终端 `wt.exe` 的弹窗行为不受影响。

### 设置与侧栏体验

- 修复终端设置「终端预览」宽屏下仍不吸顶的问题：根因是项目引入的 Mantine 无 cascade layer 样式（Card 自带 `position: relative`）必然覆盖 Tailwind `@layer utilities` 中的 `sticky`；将 sticky / grid 定位移至普通 wrapper div，仅 ≥xl 双列布局吸顶，窄屏单列保持文档流。
- 项目右键菜单新增「打开所在目录」：通过 `plugin-opener` 的 `openPath` 在资源管理器中打开项目路径；capability 新增带 scope 的 `opener:allow-open-path`；路径无效时 toast 报错不崩溃。
- 应用字体颜色控件打磨：hex 输入框改为固定紧凑宽度；原常驻的「跟随主题」禁用态按钮改为仅自定义颜色生效时显示的「恢复跟随主题」动作按钮。

### 应用字体颜色生效修复

- 修复自定义应用字体颜色多次设置只偶尔生效的问题：取色器改为 `onChange` 实时提交，在系统取色对话框内拖动即实时生效，不再依赖失焦提交。
- 对比度门槛从 WCAG 4.5 降为 1.6（仅拦截与背景几乎同色的自锁风险），并消除静默丢弃：低于 1.6 显示「颜色与背景过于接近，未应用」，1.6~4.5 显示「对比度较低，可能影响可读性」（颜色仍生效）。
- 十六进制解析与对比度计算抽取为 `src/lib/contrast.ts` 共享工具；设置页反馈改用 palette → 背景色纯映射计算，修复切换主题 / 配色瞬间按旧背景判定的时序问题。

## [V1.0.0] - 2026-06-10

### 首个正式版本

- CLI-Manager 发布首个正式版本，功能范围与 V0.2.8 一致，版本线自此进入 1.x。
- 核心能力经 0.0.x ~ 0.2.x 多轮迭代验证趋于稳定：多 Shell 内嵌终端与 JetBrains 风格灵活分屏、项目树管理、Claude / Codex 历史会话浏览与 Diff 查看、分析看板与 ccusage 用量统计、WebDAV 多设备云同步、Hook 通知与终端运行状态、签名自动更新。
- 数据结构稳定：SQLite migrations v1-v7 与 settings 存储格式保持向后兼容，旧版本可直接升级。

## [V0.2.8] - 2026-06-10

### 侧边栏项目树优化

- 目录折叠状态持久化：展开/收起完全由用户控制并记住，应用重启后保持上次状态，不再每次全部自动展开；分组被删除（含级联）或云同步覆盖后，失效的折叠记录会自动清理。
- 项目/目录行内悬浮按钮精简为仅「启动」一个：原 Clone、编辑、删除、新增子目录、新增终端、重命名共 7 个行内按钮移除，统一走右键菜单，避免误触；同步清理 `TreeContext` 中不再使用的 action 字段。
- 右键菜单视觉收紧：菜单项新增左侧图标，按「启动/分屏 → 编辑 → 删除」用分隔线分组，删除项保持红色；整体密度收紧（更窄宽度与行内边距）；历史列表右键菜单共用样式同步变紧凑。

### 设置页修复

- 修复 Mantine 主色色阶：自定义主色从单色 tuple 改为生成完整 10 级色阶（基色置于索引 6，配合 `primaryShade: 6`），`light` / `subtle` 等变体的浅色背景与深色文字取色恢复正常，`filled` 变体仍为用户选择的主色。
- 快捷键页「终端换行快捷键」由 SegmentedControl 改为按钮组，规避控件在弹窗内挂载时指示器测量错位的问题。
- 修复主题页预览卡片 sticky 吸顶：终端背景设置区移入网格布局、预览卡片 row-span 扩展，宽屏下右侧预览随滚动正确吸附。
- 设置内容滚动区启用 `scrollbar-gutter: stable`，避免滚动条出现/消失引起的布局抖动。

### 清理与体验

- 删除无引用组件 `src/components/ui/icons.ts`、`src/components/ui/switch.tsx`，并清理 `App.css` 中 6 组无引用样式（`.mini-btn`、`.ui-surface-inset`、`.ui-primary-gradient`、`.ui-tree-root-drop`、`.ui-sidebar-footer-card`、`.ui-sidebar-sync-actions`）。
- 移除未使用依赖：`@radix-ui/react-dropdown-menu`、`@radix-ui/react-switch`、`@tauri-apps/plugin-shell`；Rust 侧同步移除 `tauri-plugin-shell` 注册与 `shell:default` capability。
- 设置弹窗打开动画改为下滑进入，关闭时即时关闭不再播放缩放动画。
- 设置顶部搜索框迁移到 Mantine TextInput，与设置页其余控件风格统一。

## [V0.2.7] - 2026-06-09

### ccusage 用量分析

- 新增 ccusage 本地用量看板：通过 Rust command 调用并解析 ccusage 数据，前端展示总 Token、估算费用、最高使用日、模型数量与日报天数等摘要。
- 看板支持全部 / 年 / 月 / 日 / 自定义时间窗口筛选，并按当前窗口重算 Token 构成、峰值日摘要、Token / 费用趋势与模型拆分。
- 统计口径展示来源、报告类型与数据结构说明，并明确费用和 Token 来自本机日志估算，不等同官方账单。

### 主题与设置页优化

- 应用主题新增多套浅色 / 深色配色方案，并接入 Mantine Theme Provider，使新增图表与设置控件跟随当前配色。
- 终端主题库扩展更多深色主题，并支持按应用浅 / 深主题与配色方案自动解析终端主题。
- 设置页通用、Hook、快捷键、同步、命令模板、终端背景与主题页完成视觉收口，表单控件、卡片层级和间距更加一致。

### 终端与统计稳定性

- 优化内嵌终端激活 / 隐藏状态下的输出队列、resize 与 IME 组合输入定位，降低后台缓冲、重绘抖动和滚动异常。
- 修复终端标签与设置 / 统计面板的 followup 交互问题，提升刷新、切换与重新加载后的稳定性。
- ECharts 图表封装补齐容器尺寸与生命周期处理，减少统计看板切换时间窗口或重新加载时的空白与抖动。

### 工程内务

- 新增功能清单文档，并补充自动更新相关任务说明，便于发布前核对功能与 updater 后续事项。

## [V0.2.6] - 2026-06-09

### 自动更新

- 接入 Tauri 官方签名 updater：应用通过 updater manifest 检查新版本，在应用内完成下载与安装；配置 updater 公钥、GitHub Actions 签名 Secrets 与 `latest.json` 更新产物。
- 设置页「关于」更新 UI 支持下载进度、安装/重启确认、活跃终端数量风险提示，并保留 GitHub Release 页面兜底入口。
- 更新 manifest 缺失或格式无效时，错误提示映射为中文说明，不再直接展示英文插件报错。
- 由于旧版本缺少 updater 支持和签名更新资产，首个启用自动更新的版本仍需用户手动安装一次。

## [V0.2.5] - 2026-06-08

### 分析看板性能与筛选

- 分析看板时间范围从固定天数改为手动开始/结束日期选择，默认本周一到今天。
- 分析看板打开后默认选择项目下拉框中的第一个项目；没有项目时回退到全部项目。
- 统计加载接入前端查询缓存与后端历史索引 generation 聚合缓存，重复打开同条件看板优先复用结果，刷新按钮仍会强制刷新。
- 打开分析看板不再额外触发历史会话列表加载，降低入口等待时间。

### 快捷键与命令面板体验

- 会话历史快捷键纳入设置页，默认 `Ctrl+K`，支持修改、清空并在未设置时显示“未设置快捷键”。
- 会话历史工具栏按钮支持再次点击关闭，提示文案随当前快捷键配置同步更新。
- 命令面板打开后直接展示默认条目，并补充键盘操作与 `Esc` 关闭提示。
- 快捷键冲突检测忽略空绑定，清空后的快捷键不会触发对应全局动作。

## [V0.2.4] - 2026-06-05

### JetBrains 风格灵活终端分屏

- 终端工作区升级为运行时 pane tree，支持 Split Right、Split Down、Unsplit、嵌套分屏与拖拽分隔线调整相邻 pane 比例，满足左右、上下及混合嵌套布局。
- 每个 pane 拥有独立终端 Tab 栏，保留原有运行中脉冲、待处理、失败、完成等状态视觉；支持 pane 内拖拽排序、拖到其它 pane、Move to Other Split，以及 pane 内 Tab 溢出滚动与列表控制。
- Tab 拖拽新增 DragOverlay 跟随鼠标，并支持落到 pane 中心移动或落到 left/right/top/bottom 边缘以现有 session 创建分屏；边缘落点显示灰色半透明预览，不新建 PTY、不复制 terminal。
- pane 本地 Tab 操作补齐关闭其它、关闭左侧、关闭右侧等动作，避免多 pane 场景下误影响其它分屏。
- 分屏入口覆盖终端 Tab 右键菜单、命令面板与侧栏项目树：Tab 分屏可选择空终端或指定项目，侧栏项目树分屏会在新 pane 中直接启动所选项目终端。
- 终端设置的「终端行为」新增 Unsplit 行为选项，可选择取消分屏时合并到相邻 pane，或关闭当前 pane 内会话。
- 本版本分屏布局仅在运行时生效，不做 pane 布局持久化与重启恢复，避免引入不必要的恢复复杂度。

### 终端输出搜索

- 内嵌 xterm 接入 `@xterm/addon-search`，支持在终端输出中实时搜索并高亮匹配内容。
- 新增 `Ctrl+F` 搜索浮层，展示匹配计数，并支持上一个 / 下一个结果导航。
- 搜索浮层会跟随终端主题；关闭后清理高亮并把焦点恢复到当前终端。

### 终端紧凑版

- 收紧终端顶部工具栏与终端区域外层留白，降低内嵌终端的卡片感。
- 终端内容区去掉单侧 padding，避免普通模式和背景图模式出现不一致的左侧空隙。
- 同步更新 npm、Tauri 与 Rust 版本元信息到 `0.2.4`。

## [V0.2.2] - 2026-06-04

### Hook 自定义目录联动历史统计

- Claude / Codex Hook 设置中的自定义配置目录会同步用于历史会话读取：Claude 读取 `<配置目录>/projects`，Codex 读取 `<配置目录>/sessions`。
- 历史列表、搜索、会话详情、删除、Prompt 列表与分析看板统计统一使用同一套历史根目录解析，避免不同入口读取结果不一致。
- 历史索引、文件扫描与前端统计缓存按 Claude / Codex 目录隔离，切换目录后不会继续命中旧目录数据。

## [V0.2.1] - 2026-06-03

### 会话历史增强

- 会话历史从当前终端 Tab 打开时默认按当前项目过滤，并根据项目配置的 CLI 工具自动选择 Claude / Codex 来源；左上角新增项目筛选，可在全部项目与具体项目之间切换。
- 会话历史列表新增删除入口，删除前二次确认，并通过 Rust 后端校验历史文件边界后删除本地 JSONL 文件，同时清理前端状态、会话元数据与历史缓存。
- 历史列表与全局搜索支持按项目路径过滤，兼容 Claude 项目 key 与 Claude / Codex JSONL 中的工作目录信息。

### 会话历史 Tab 交互修复

- 会话历史作为独立 Tab 保持打开时，切回历史 Tab 不再重新查询或重置来源、项目筛选与当前内容。
- 修复项目筛选“全部项目”空值触发 Radix Select 运行时错误导致历史页黑屏的问题。
- 修复在会话历史页新建内部终端后不会自动跳转的问题；新建终端会自动激活并显示在会话历史 Tab 右侧。

### 精简模式与命令面板体验

- 
pm run dev` 改为通过 `scripts/dev-server.mjs` 启动 Vite：端口 1420 已有 CLI-Manager 开发服务时自动复用，若被其他进程占用则明确报错，减少 Tauri 开发启动冲突。
- 命令面板接入共享弹层、输入框与卡片样式，并优化分组标题与选中态，使 Ctrl+P 入口与精简模式视觉保持一致。
- 项目树 CLI 工具徽标改为轻量点状色标，降低 Claude / Codex / Gemini 标识在侧栏中的视觉噪音。

### 性能与启动优化

- 会话历史列表与搜索结果接入虚拟滚动，降低大量历史记录下的 DOM 渲染开销，并保留时间分组、搜索命中与加载更多状态。
- 应用启动后的自动同步与版本检查延后到首屏完成后执行，减少启动阶段阻塞与首屏抖动。
- 终端输出写入与渲染路径继续收紧：保留隐藏标签页有界缓冲，并增强 WebGL 渲染失败或上下文丢失后的降级稳定性。

### 项目树与历史列表修复

- 修复折叠分组参与拖拽排序时的交互问题，项目树节点在折叠/展开和拖拽状态下保持一致。
- 合并远端历史会话改动时保留虚拟列表与删除入口，避免历史列表在合并后丢失性能优化或删除操作。
- 历史会话查看流程补充路径、来源与项目边界校验，降低跨项目读取历史文件的风险。

## [V0.2.0] - 2026-06-01

### 历史用量统计入口

- 侧栏底部恢复历史用量统计看板入口，点击后全局打开既有分析看板。
- 移除侧栏底部云同步上传/下载快捷按钮，云同步状态入口保留并跳转同步设置。
- 修复分析看板全局挂载后的黑屏问题，并兼容 Radix Select 不允许空字符串选项值的约束。

### 终端标签运行状态

- 终端标签状态点升级为统一运行态：支持“运行中 / 待审批 / 已完成 / 异常退出”，并按 `待审批 > 异常退出 > 运行中 > 已完成` 优先级合并 Hook 与 shell 状态。
- Claude Code 与 Codex CLI 的 `UserPromptSubmit` hook 会将对应标签切换为“运行中”，避免 CLI 刚启动就误显示运行中。
- 新增 PowerShell / pwsh 通用 shell 运行监控，通过会话级私有 OSC marker 更新命令开始、完成与异常退出状态；设置页可关闭该监控。

### 终端 Shell 设置

- 新增项目弹窗与终端设置的默认 Shell 下拉框新增独立 `Git Bash` 选项，保存值为 `gitbash`，不改变现有 `Bash` 行为。
- `gitbash` 会从 Git for Windows 常见安装路径、Git PATH 目录与可用的 Windows 注册表信息解析 Git Bash。
- 找不到 Git Bash 时，应用会报告明确错误，不再回退到缺失的 `bash.exe`。

### Hook 设置增强

- 修复 Claude / Codex Hook 自定义配置目录未持久化的问题，切换设置页后继续保留用户选择的安装位置。
- Claude / Codex Hook 设置页新增运行中 Hook 安装状态，展示 `UserPromptSubmit` 是否已写入。
- Codex Hook 安装状态新增 `config.toml` 路径与 `[features].hooks` 检查项，并将其纳入“已安装”判定。
- Hook 弹框新增全局开关与自动关闭时间配置；关闭弹框后仍保留终端标签状态点更新。

### Codex Hook 通知

- 新增 Codex CLI hook 桥接，复用本地回环通知服务接收 `PermissionRequest` / `Stop` 事件，并按来源区分 `claude` / `codex` 通知来源。
- 终端标签通知逻辑扩展为兼容 Claude 与 Codex，切换到目标标签后自动清理对应通知。
- 新增 Codex hook 安装/卸载逻辑，写入 `~/.codex/hooks.json` 与 `~/.codex/config.toml`，并生成 
otify-cli-manager-codex-attention.ps1` / 
otify-cli-manager-codex-finished.ps1`。

### Hook 设置调整

- Hook 设置页拆分为 Claude / Codex 两套配置状态与操作，分别展示路径、安装状态和安装/删除入口。
- Claude Hook 安装逻辑继续只处理 `settings.json` 内的 `Notification` / `Stop` / `StopFailure`，避免覆盖用户自定义 hook。
- Hook bridge 日志文案统一为 CLI hook，便于区分来源。
- Hook 设置页 Claude 配置入口按钮改为“选择 Claude 目录”，并将刷新状态按钮移到安装操作之后。

### 终端修复

- 修复 Codex CLI 高频重绘时反复发送光标显示/隐藏 ANSI 序列导致内嵌终端光标快速闪动的问题；前端延迟合并 `CSI ?25h`，并保留 `CSI ?25l` 立即生效。
- 修复内部终端标签与左侧项目树选中态不同步的问题：切换项目终端标签会同步选中对应项目；选中已有终端的项目时会激活第一个匹配标签。
- 修复项目行启动按钮双击时事件冒泡到项目行双击处理，导致一次操作额外创建终端的问题；显式启动仍允许同项目多开终端。

### 启动体验修复

- 主窗口启动时默认居中显示，不再出现在屏幕左上角。
- 启动首帧使用默认深色背景，并在设置加载完成前延迟渲染侧栏与终端布局，避免白屏闪烁和左右区域抖动。

## [V0.1.8] - 2026-05-29

### Claude Hook 标签通知

- 新增 Claude Code Hook 桥接：应用启动本地回环通知服务，为每个 PTY 会话注入 `CLI_MANAGER_TAB_ID`、`CLI_MANAGER_NOTIFY_PORT` 与 `CLI_MANAGER_NOTIFY_TOKEN`，接收 `Notification` / `Stop` / `StopFailure` 事件并映射到对应终端标签。
- 终端标签状态点从进程状态切换为 Claude 通知状态，支持“需要处理 / 已完成 / 执行异常”三种提示；切换到目标标签后自动清除该标签通知。
- 右上角新增 Claude Hook 悬浮通知卡片，支持查看目标标签、忽略、关闭单条通知；多条通知按从上到下固定间距排列，不再依赖鼠标悬浮展开。

### Hook 设置

- 设置页新增「Hook 设置」入口，可选择 Claude 配置目录，一键安装或删除 
otify-cli-manager-approval.ps1` 与 
otify-cli-manager-finished.ps1`。
- 安装逻辑会合并写入 Claude `settings.json` 的 `Notification`、`Stop`、`StopFailure` hook，不删除用户自定义 hook；删除时只清理 CLI-Manager 自己的脚本与命令。
- Hook 设置页展示 Claude 配置目录、hooks 目录、settings.json 路径与安装状态，并统一 Notification 脚本和 Stop / StopFailure 脚本检测框尺寸。

## [V0.1.6] - 2026-05-27

### WebDAV 同步增强

- WebDAV 云同步支持按设备名称保存独立快照，默认设备名来自系统计算机名，避免多设备项目路径互相覆盖。
- 设置页新增应用打开/关闭时自动同步动作，可分别配置为关闭、上传或下载；自动同步失败或冲突只提示，不阻塞启动/退出。
- 手动上传/下载前新增本地与云端摘要对比弹框；从云端恢复支持按项目、分组、命令模板选择覆盖范围。
- 从云端恢复时若当前设备云端快照为空，会提示“无法从云端同步”并阻止覆盖本地；首次上传仍可创建云端设备快照。
- 更新 WebDAV 同步契约 spec，明确设备名清洗、远端路径、冲突策略、旧快照兼容与部分覆盖规则。

### 终端修复

- 禁用应用启动时自动恢复历史终端会话，避免旧会话在启动阶段自动重建 PTY；启动流程仍会加载设置、同步配置与项目列表。
- 修复终端容器异常变窄时向后端同步过小 cols/rows 的问题：前端忽略不可见或低于最小尺寸的 resize，后端对 PTY resize 尺寸增加下限保护。

## [V0.1.5] - 2026-05-26

### 设置与侧栏 UI 优化

- 主界面侧栏底部入口精简：移除主题选择、统计看板、外部终端与精简模式快捷开关，仅保留云同步入口，并在其后提供设置按钮。
- 设置页信息架构调整：「终端主题」更名为「终端设置」，集中默认 Shell、外部 PowerShell、终端字体、实时预览、终端主题与背景配置；内部 tab id 继续沿用 `terminal-theme`。
- 「侧栏与行为」移回通用设置，包含精简模式、侧栏密度、关闭按钮行为与调试模式；精简模式置顶展示但移除「推荐」标签。
- 「主题详情」与「终端实时预览」合并为「终端预览」：窄屏时位于「终端行为」与「终端主题模式」之间，宽屏时保持右侧预览布局。
- 设置选择卡片去除选中态外圈光晕，保留边框、背景与文字颜色作为基础选中反馈。

### 终端背景图自定义

- 内置终端支持自定义背景图片（JPEG / PNG / GIF），可调整图片不透明度、适配模式（cover / contain / center / tile）、9 宫格位置、高斯模糊与暗化覆盖。
- 全局生效；终端 Tab 右键菜单新增「隐藏/显示背景图」，临时隐藏不影响全局设置，会话关闭后状态清理。
- 后端新增 `src-tauri/src/commands/background.rs`：`save_background_image` / `cleanup_unused_backgrounds` / `background_image_exists` 三个 Tauri command。
- 图片以 SHA-256 内容寻址命名，复制到 `$APPLOCALDATA/backgrounds/<hash>.<ext>`；包含 `validate_relative_path` + canonicalize 双层路径防护，`assetProtocol.scope` 严格锁定到 `$APPLOCALDATA/backgrounds/**`。
- 设置入口并入「主题」页：新增 `src/components/settings/pages/TerminalBackgroundSection.tsx`，提供开关、图片选择、滑杆、9 宫格定位、缩略图预览与缺失提示。
- 启动时若背景图文件缺失（设备迁移 / 用户清理）会优雅回退至无背景图状态，并在设置页提示重选。
- 关联引入 `tauri-plugin-fs`（受 capability 限制于 `fs:default`）与 `tempfile`（仅作为 dev dep）。

### 终端渲染修复

- 修复开启背景图时部分 DOM 文字（输入区 textarea / 链接层 / 装饰层 / 滚动条等）变模糊的问题：`.ui-terminal-bg-layer` 改用 `position: relative + z-index: 0` 建立 stacking context，替代 `isolation: isolate`，避免 GPU 合成层提升导致 DOM 子像素抗锯齿降级为灰阶。
- 修复带 SGR 高亮的小字号文字在高频背景图（如插画 / 复杂图案）上发糊、颜色异常的问题：`applyTransparency(theme, darkenPct)` 根据用户「暗化」值在 cell 背景注入深色 alpha 地板（系数 0.6），字符边缘 subpixel 像素叠加到稳定深色底而非花花绿绿的图像像素，文字边缘清晰可读，图片仍透出。
- xterm `allowTransparency` 改为构造期无条件 `true`，配合 hot-update effect 仅切换 `terminal.options.theme`，避免在背景图开关时整体重建 Terminal 导致 scrollback / PTY 连接丢失。

## [V0.1.4] - 2026-05-22

### 终端渲染修复

- 修复内部终端在显示带 ANSI 颜色的 diff 日志（如 `gh run view --log` 输出的 GitHub Actions 日志）时，左侧出现红色竖条 / 背景串色的间歇性渲染异常。
- 根因为 PTY reader 在 chunk 边界切断了 UTF-8 多字节字符或 ANSI CSI/OSC 转义序列，残字节被 xterm 解读为 SGR 参数从而污染背景色状态。
- 后端新增 `pty::boundary::safe_emit_boundary` 字节流边界保护：emit 前回退到最近的 UTF-8 字符边界与 ANSI 序列终结点，未完成的残尾延迟到下一轮拼接；覆盖 CSI / OSC / DCS / SOS / PM / APC / 2-byte ESC / ESC + intermediate 各类序列；含 256KB 兜底防止异常源端导致内存增长。
- 前端 `XTermTerminal` 将模块级共享 `TextDecoder` 改为 per-session 实例 + `{ stream: true }` 流式解码模式，避免跨会话状态污染；`WebglAddon` 注册 `onContextLoss` 回调，GPU 上下文丢失时自动 dispose 并回落 Canvas 渲染。
- 新增 22 个 Rust 单元测试（含穷举所有切点的 `stress_all_split_points_reconstruct` 与 500 次随机切点的 `stress_random_split_reconstructs_original`）保证字节流契约。

### 性能优化

- `src-tauri/src/commands/history.rs`：历史扫描移出 async runtime，避免阻塞主调度。
- `src/components/XTermTerminal.tsx`：削减非激活终端的 buffering，降低后台标签内存与渲染开销。
- `src/components/HistoryWorkspace.tsx` / `src/components/history/historyViewUtils.tsx`：避免历史视图中重复的 lower-case 与搜索工作。
- `src/components/history/DiffModal.tsx` / `src/lib/diffParser.worker.ts`：减小大 diff payload 体积。
- `src/stores/settingsStore.ts` / `src/components/settings/pages/GeneralSettingsPage.tsx`：高频 settings 写入做节流，降低 store 持久化压力。
- `src-tauri/src/sync/mod.rs` / `src-tauri/src/webdav/mod.rs`：收紧 sync / WebDAV 导入路径，减少 CPU 与内存占用。

### 终端主题扩展

- `src/lib/terminalThemes.ts` 新增 5 套终端配色：
  - Catppuccin Mocha / Macchiato / Latte
  - Gruvbox Dark / Light

### 工程内务

- 引入 Trellis 工作流脚本与 spec 目录（`.trellis/`），用于本地任务管理与代码规范沉淀。
- `.gitignore` 收纳 `.agents/` / `.codex/` / `.xcodemap/` 本地工具目录。

## [V0.1.3] - 2026-05-22

### 精简模式与终端输入修复

- 修复精简模式在最大化或全屏状态下切换设置时强制还原窗口的问题。
- 修复终端中文输入法组合输入期间可能触发滚动跳动的问题。

### 设置入口跳转修复

- 修复侧栏左下角「云同步」入口点击后只能进入设置首页（通用）的问题，现在会直接打开「设置 - 同步」页签。
- `SettingsModal` 支持 `initialTab` 参数；`Sidebar` / `SidebarFooter` / `SyncStatusIndicator` 的 `onOpenSettings` 升级为 `(tab?: SettingsTab) => void`，云同步入口传入 `"sync"`。

## [V0.1.0] - 2026-05-12
### 内部终端性能优化

- 优化 PTY 输出渲染：将高频输出合并后限频写入 xterm，降低 Claude Code / Codex 等 Node CLI 的持续 CPU 占用。
- 非激活终端降频刷新并关闭光标闪烁，减少后台标签页的空闲渲染开销。
- 移除默认 WebGL 渲染插件，降低长时间交互会话的显存和内存压力。
- 后端 PTY 读取缓冲从 4KB 提升到 16KB，减少大输出场景下的事件分发次数。

### 更新检测

- 应用启动后自动静默检查 GitHub 最新 Release；发现新版本时弹出提示，可直接前往更新页面。

## [V0.0.9] - 2026-04-21
### 精简模式启动器

- 新增精简模式：隐藏内嵌终端，并将项目启动行为切换为外部终端启动
- 将精简模式入口移动到主页面侧栏底部，并统一“外部终端”和“精简模式”的卡片样式
- 调整精简模式的窗口宽度切换逻辑：开启时收窄到 350，关闭时恢复到进入前宽度
- 同步更新本地项目说明和忽略规则等当前工作区内的相关改动

## [V0.1.2] - 2026-05-22

### 性能优化与增加主题

- 增加了新的主题。
- 优化了性能。

## [V0.1.1] - 2026-05-21

### 精简模式启动器

- 优化精简模式启动器与应用生命周期流程。
- 修复精简模式启动器项目树与主内容区域重叠问题。
- 统一共享表单控件在面板中的视觉与交互。

## [V0.0.8] - 2026-04-02

### 版本号显示与更新检测

- 新增 `src-tauri/src/commands/version.rs`：`get_app_version` command，返回应用版本号与名称。
- 新增 `src/stores/updateStore.ts`：更新状态管理，支持检查更新、状态流转、错误处理。
- 新增 `src/components/settings/AboutSection.tsx`：设置页面「关于」区块，显示当前版本号与检查更新按钮。
- 修改 `src/components/settings/pages/GeneralSettingsPage.tsx`：底部集成 AboutSection 组件。
- 更新检测通过 GitHub API（`dark-hxx/CLI-Manager` 仓库）获取最新 Release，支持版本比较与 Release Notes 展示。
- 有新版本时显示版本卡片，点击「下载更新」通过 `tauri-plugin-opener` 打开浏览器。

## [V0.0.7] - 2026-03-31

### WebDAV 云同步

- 新增 `src-tauri/src/webdav/` 目录：WebDAV 客户端实现，支持 CONNECT/GET/PUT/DELETE 请求。
- 新增 `src-tauri/src/sync/` 目录：同步数据打包、解包、冲突检测逻辑。
- 新增 `src-tauri/src/commands/sync.rs`：`sync_test_connection` / `sync_upload` / `sync_download` Tauri commands。
- 新增 `src/stores/syncStore.ts`：同步状态管理，支持 WebDAV 配置、上传/下载、冲突解决。
- 新增 `src/components/settings/pages/SyncSettingsPage.tsx`：WebDAV 配置页面，支持 URL、用户名、密码输入与连接测试。
- 新增 `src/components/sidebar/SyncStatusIndicator.tsx`：侧栏底部同步状态指示器，显示同步状态、上次同步时间、上传/下载按钮。
- SQLite migration v7：新增 `sync_meta` 表，存储设备 ID 与最后同步时间。
- 同步范围：项目、分组、命令模板；支持冲突检测与本地/远程优先解决策略。

### 终端会话恢复

- 新增 `src/stores/sessionStore.ts`：使用 `tauri-plugin-store` 持久化终端会话元数据到 `sessions.json`。
- 修改 `src/lib/types.ts`：`TerminalSession` 扩展 `cwd`/`shell`/`envVars`/`startupCmd` 字段；新增 `PersistedSplit` 类型。
- 修改 `src/stores/terminalStore.ts`：新增 `restoreSessions` 方法，刷新后重建 PTY 并恢复分屏布局；应用关闭时清除持久化数据。
- 修改 `src/App.tsx`：初始化流程加载 `sessionStore` 与 `syncStore`，调用 `restoreSessions` 恢复终端。

## [V0.0.6] - 2026-03-26

### UI Refactor
- 设置系统完成容器拆分：新增 `src/components/settings/` 下布局、导航、顶部栏与四个页面（通用/终端主题/快捷键/命令模板），`SettingsModal` 改为页面级容器。
- 设置弹层改为全屏覆盖并保留系统标题栏区域，修复打开设置后右侧大面积留白与布局错位问题；`SettingsModal` 通过 `Portal` 挂载，避免受侧栏容器裁剪影响。
- 主界面按 `prototype/风格/DESIGN.md` 重构视觉体系：落地 Surface Layering、No-Line Rule、Primary 渐变 CTA、Glass 浮层与统一状态层级。
- 侧栏与终端工作区重构：`Sidebar`、`ProjectTree`、`TreeNodeItem`、`TerminalTabs`、`WindowTitleBar`、`EmptyState` 样式统一，去除硬分割线，改为背景层级区分。
- Command Template / Command History 面板样式统一为玻璃浮层；上下文菜单、按钮、输入框、分段控件统一交互反馈与 focus ring。

### 主题与可读性修复
- 修复“浅色应用 + 黑色终端”场景下终端空态文案对比度不足问题：新增 inverse 文本 token，并为终端空态启用高对比模式。
- 增强“配色方案卡片”选中态可见性：增加明显高亮环、选中徽标与色块强化，提升当前方案识别效率。
- 修复配色联动问题：浅色配色方案不再固定红色强调色，左侧树与选中态颜色随 `warm-paper / cream-green / ink-red` 方案切换。

### 其他
- 终端主题预设补充元数据（`family` / `tone`）用于主题页分类展示与筛选。
- 命令模板作用域支持强化（全局/项目/会话）并补充相关设置页交互收口。

## [V0.0.5] - 2026-03-25

### 分析看板图表升级（S1~S4）

#### S1：趋势 + Token 构成
- 新增 `src/components/stats/StatsTrendChart.tsx`：会话/消息趋势组合图，支持 hover、键盘聚焦与日期下钻。
- 新增 `src/components/stats/StatsTokenDonut.tsx`：输入/输出 Token 环形构成图。
- `src/components/stats/StatsPanel.tsx`：接入 C1/C2/C3 到主分析区。

#### S2：项目与模型构成
- 新增 `src/components/stats/StatsProjectBar.tsx`：项目活跃 TopN 横向柱图，支持点击柱条按项目过滤。
- 新增 `src/components/stats/StatsModelComposition.tsx`：模型构成图（前 5 模型 + 其他合并）。
- `src/components/stats/StatsPanel.tsx`：接入 C4/C5 图表组件。

#### S3：热力图统一交互
- `src/components/stats/TimelineHeatmap.tsx`：统一图表交互样式（hover/selected 高亮、键盘方向键导航、Enter/Space 下钻、增强 a11y 标签）。

#### S4：后端扩展并落地
- `src-tauri/src/commands/history.rs`：扩展 `history_get_stats` 返回字段：
  - `daily_series`
  - `source_distribution`
  - `project_efficiency`
  - `hourly_activity`
- `src/lib/types.ts` + `src/stores/historyStore.ts`：补充新字段类型定义与归一化。
- 新增图表组件：
  - `src/components/stats/StatsTokenTrendChart.tsx`（C7 Token 日趋势）
  - `src/components/stats/StatsSourceComparisonChart.tsx`（C8 来源对比）
  - `src/components/stats/StatsProjectEfficiencyScatter.tsx`（C9 项目效率散点）
  - `src/components/stats/StatsHourlyActivityChart.tsx`（C10 活跃时段分布）
- `src/components/stats/StatsPanel.tsx`：接入 C7~C10。

### 分析看板

#### 历史统计后端
- `src-tauri/src/commands/history.rs`：新增 `history_get_stats`，支持按来源/项目/时间范围聚合历史会话统计。
- 统计维度包含：会话数、消息数、输入/输出 Token、项目活跃排行、模型占比、日级热力图数据。
- `src-tauri/src/lib.rs`：注册 `history_get_stats` command。

#### 前端数据与类型
- `src/lib/types.ts`：新增 Stats 相关类型（项目排行、模型占比、热力图、整体 payload）。
- `src/stores/historyStore.ts`：新增 `loadingStats`、`stats`、`loadStats`，并补充后端返回结构归一化。

#### 分析看板 UI
- 新增 `src/components/stats/StatsPanel.tsx`：统计卡片、项目排行、模型占比、日期会话清单。
- 新增 `src/components/stats/TimelineHeatmap.tsx`：活跃热力图，支持点击日期。

#### 入口与挂载调整
- `src/components/sidebar/index.tsx`：新增看板入口按钮，位置在“设置”按钮左侧。
- `src/App.tsx`：全局挂载 `StatsPanel`，避免只覆盖侧边栏区域。
- `src/components/HistoryWorkspace.tsx`：移除历史详情区内的看板入口，防止入口重复。

### 核心增强

#### 历史会话列表与交互
- `src/components/HistoryWorkspace.tsx`：新增会话时间分组（Today/Yesterday/This Week/This Month/Earlier）
- `src/stores/settingsStore.ts`：新增 `historySidebarWidth`，历史侧栏宽度可持久化
- `src/components/HistoryWorkspace.tsx`：优化左右拖拽性能（拖动过程帧节流，松手后持久化）
- `src/components/HistoryWorkspace.tsx`：修复拖拽宽度计算问题（相对容器左边界计算），恢复可拖动性
- `src/components/HistoryWorkspace.tsx`：移除分支筛选（历史日志分支值稳定性不足）

#### Diff 视图增强
- 新增 `src/components/history/DiffModal.tsx`：支持 Unified Diff 与 Codex `*** Begin Patch` 风格展示
- `src/components/HistoryWorkspace.tsx`：接入 Diff 入口与“跳回触发消息”联动
- `src/components/history/DiffModal.tsx`：新增行级高亮（新增/删除/hunk/header）
- `src/components/history/DiffModal.tsx` + `src/App.css`：修复横向滚动体验，代码块内独立滚动并保留可见滚动条样式

#### 历史解析兼容增强
- `src-tauri/src/commands/history.rs`：增强 `parse_message`，支持从 `custom_tool_call` / `tool_call` / `file-history-snapshot` 中提取 patch 内容
- `src-tauri/src/commands/history.rs`：新增 `looks_like_patch` 规则，提升 diff 命中率并降低无关内容噪声

#### 模板作用域增强
- `src/stores/templateStore.ts`：新增会话级模板（内存态）与生命周期清理逻辑
- `src/components/CommandTemplatePanel.tsx`：模板创建支持全局/项目/会话作用域
- `src/components/CommandPalette.tsx`：模板检索按当前项目 + 当前会话上下文合并

### 验收

#### 历史会话后端能力
- 新增 `src-tauri/src/commands/history.rs`，提供 `history_list_sessions`、`history_get_session`、`history_search` 三个 Tauri commands
- 支持扫描 Claude 与 Codex 的本地会话 JSONL 文件，提取消息、标题、时间、分支等摘要信息
- `src-tauri/src/commands/mod.rs` / `src-tauri/src/lib.rs` 注册历史命令
- SQLite migration v6：新增 `session_meta` 表与索引（别名、收藏、标签等会话元数据）

#### 历史会话前端工作区
- 新增 `src/stores/historyStore.ts`，统一管理历史工作区状态、会话列表、全局搜索、会话详情与元数据更新
- 新增 `src/components/HistoryWorkspace.tsx`，支持：
  - 来源筛选（Claude/Codex）
  - 全局搜索命中跳转
  - 会话内搜索高亮与上下跳转
  - 别名/标签编辑与收藏
- `src/components/TerminalTabs.tsx` 集成 History 入口按钮并支持切换历史工作区
- `src/components/CommandPalette.tsx` 新增“打开历史会话”动作
- `src/hooks/useKeyboardShortcuts.ts` 新增：
  - `Ctrl+K` 打开历史会话并聚焦全局搜索
  - `Ctrl+F` 在历史工作区内聚焦会话内搜索
- `src/lib/types.ts` 新增 History 相关类型定义

#### 其他
- `src-tauri/.gitignore` 增加 `/target-check*/`，避免临时校验目录入库

## [V0.0.4] - 2026-03-18

### UI 优化（按 `ui-optimization.md` 实施）

#### 设计系统与视觉统一
- `App.css` 重构为 Tailwind CSS 4 `@theme` Token 模式，统一主题色与动画时长变量
- 新增 `lucide-react` 图标体系，替换主要内联 SVG，统一图标尺寸与线宽风格
- `App.tsx` 挂载 `sonner` 的 `<Toaster />`，建立全局通知能力（含主题适配）

#### 侧边栏架构重构
- `Sidebar.tsx` 拆分为 `src/components/sidebar/` 模块化结构（`index.tsx` + `TreeNodeItem.tsx` + `TreeContext.tsx`）
- 新增树操作上下文 `TreeContext`，减少层层透传回调，提升可维护性
- 新增侧边栏拖拽调宽（180-500px）并持久化到 `settingsStore.sidebarWidth`

#### 交互体验增强
- 新增 `src/components/ui/EmptyState.tsx` 与 `src/components/ui/Skeleton.tsx`，用于终端空态与项目区加载态
- `TerminalTabs.tsx` 终端空态升级，提供显式引导动作
- `ConfigModal.tsx` / `ConfirmDialog.tsx` / `SettingsModal.tsx` / `CommandPalette.tsx` 等组件统一进入动画
- `src-tauri/tauri.conf.json` 增加窗口最小尺寸（`minWidth: 800`, `minHeight: 500`）

### Bug 修复
- **[High]** 终端 Tab 切换后内容混乱
  - `XTermTerminal.tsx`：ResizeObserver 回调增加可见尺寸守卫，隐藏 Tab 不再向 PTY 发送 `0 cols/rows`
  - `XTermTerminal.tsx`：新增激活态重算逻辑，Tab 切回时主动 `fit()` 恢复终端网格
  - `SplitTerminalView.tsx` / `TerminalTabs.tsx`：透传 `isActive` 至终端组件
- **[High]** 内置终端在底部输入中文时，候选框触发界面抽搐变形
  - `XTermTerminal.tsx`：`fit()` 改为 `requestAnimationFrame` 合并调度，避免高频重复重排
  - `XTermTerminal.tsx`：ResizeObserver 增加尺寸去重（微小抖动不触发 fit）
  - `XTermTerminal.tsx`：输入法组合输入（`compositionstart/end`）期间暂停自动 fit，结束后一次性重算
- **[Medium]** 外部终端启动失败缺少可见反馈
  - `externalTerminal.ts`：启动异常从控制台日志升级为 `toast.error` 用户提示

## [V0.0.3] - 2026-03-16

### 功能扩展

#### 3.2 终端分屏
- 新增 `src/components/SplitTerminalView.tsx` — 分屏渲染组件，支持水平/垂直分割，可拖拽分隔条调整比例（20%-80%）
- 修改 `src/stores/terminalStore.ts` — 新增 `SplitState` 类型、`splits` 状态、`splitTerminal`/`unsplitTerminal`/`setSplitRatio` 方法
- 修改 `src/components/TerminalTabs.tsx` — 用 SplitTerminalView 替换直接渲染，右键菜单增加分屏/取消分屏选项

#### 3.3 命令面板（Ctrl+P）
- 新增 `src/components/CommandPalette.tsx` — 全局命令面板，模糊搜索项目/命令模板/操作，键盘导航（↑↓ 选择、Enter 执行、Escape 关闭）
- 修改 `src/hooks/useKeyboardShortcuts.ts` — `Ctrl+P` 触发命令面板，不受输入框焦点影响
- 修改 `src/stores/settingsStore.ts` — 新增 `commandPalette` 快捷键，加载时合并新旧快捷键配置防止字段缺失
- 修改 `src/components/SettingsModal.tsx` — 快捷键设置面板增加"命令面板"项
- 修改 `src/App.tsx` — 挂载 CommandPalette 组件

#### 终端 Tab 拖拽排序
- 修改 `src/stores/terminalStore.ts` — 新增 `reorderSessions` 方法
- 重写 `src/components/TerminalTabs.tsx` — 提取 `SortableTab` 组件，集成 dnd-kit 水平拖拽排序，5px 激活距离，拖拽半透明反馈

### 外部终端增强
- 新增 `src-tauri/src/commands/shell.rs` — `open_windows_terminal` Tauri command，支持多 Tab 批量打开、按项目 Shell 配置启动
- 修改 `src/lib/externalTerminal.ts` — 前端 `openWindowsTerminal` 接口对接后端 command

### 日志系统
- 新增 `src-tauri/src/commands/logging.rs` — `set_debug_logging` command，支持运行时切换日志级别
- 新增 `src/lib/logger.ts` — 前端日志桥接，`attachConsole` 接收 Rust 日志，`logInfo`/`logWarn`/`logError` 显式记录

### Bug 修复
- **[High]** `lib.rs` — 日志时区从 UTC 改为本地时区（`TimezoneStrategy::UseLocal`）
- **[High]** `shell.rs` — 外部终端标题被 Shell 覆盖，添加 `--suppressApplicationTitle` 参数
- **[High]** `XTermTerminal.tsx` — 终端内 Ctrl+V 粘贴无效，添加剪贴板读取并写入 PTY
- **[High]** `logger.ts` — `wrapConsole` + `attachConsole` + Webview 日志目标形成递归死循环，移除 `wrapConsole` 修复

## [V0.0.2] - 2026-03-13

### 功能扩展

#### 2.1 命令历史记录与搜索
- 新增 `src/stores/commandHistoryStore.ts` — 命令历史 Zustand store，SQLite 持久化，最大 1000 条 FIFO 清理
- 新增 `src/components/CommandHistoryPanel.tsx` — 终端 Tab 栏命令历史下拉面板，支持搜索和一键重放
- 修改 `src/components/XTermTerminal.tsx` — 添加 `inputBuffer` 追踪键入，Enter 时自动记录命令
- 修改 `src/components/TerminalTabs.tsx` — 集成 CommandHistoryPanel 按钮
- 修改 `src/lib/types.ts` — 新增 `CommandHistoryEntry` 接口
- SQLite migration v4：`command_history` 表 + 索引（project_id、executed_at）
- 自动去重：同项目连续相同命令不重复记录

#### 2.2 拖拽排序
- 新增依赖 `@dnd-kit/core`、`@dnd-kit/sortable`、`@dnd-kit/utilities`
- 修改 `src/components/Sidebar.tsx` — 集成 dnd-kit，`TreeNodeItem` 使用 `useSortable` hook
- 支持根级和分组内拖拽排序，排序结果持久化到 SQLite
- 修改 `src/stores/projectStore.ts` — 新增 `reorderItems()` 方法

#### 2.3 空状态引导
- 修改 `src/components/Sidebar.tsx` — 无项目时显示欢迎信息、快速添加按钮和使用提示

#### 2.4 项目健康检查
- 新增 `src-tauri/src/commands/fs.rs` — `check_paths_exist` Tauri command，批量验证路径有效性
- 修改 `src-tauri/src/commands/mod.rs` — 注册 `fs` 模块
- 修改 `src-tauri/src/lib.rs` — 注册 `check_paths_exist` handler
- 修改 `src/stores/projectStore.ts` — `fetchAll()` 调用路径验证，维护 `projectHealth` 状态
- 修改 `src/components/Sidebar.tsx` — 路径无效时项目节点显示警告三角图标

#### 2.5 多 Shell 支持
- SQLite migration v5：`projects` 表新增 `shell` 列（默认 `powershell`）
- 修改 `src-tauri/src/pty/manager.rs` — 新增 `resolve_shell()` 支持 powershell/cmd/pwsh/wsl/bash
- 修改 `src-tauri/src/commands/terminal.rs` — `pty_create` 新增 `shell` 参数
- 修改 `src/stores/terminalStore.ts` — `createSession` 传递 shell 参数
- 修改 `src/components/ConfigModal.tsx` — 新增 Shell 下拉选择器
- 修改 `src/lib/types.ts` — Project 接口新增 `shell` 字段，新增 `SHELL_OPTIONS` 常量
- 修改 `src/lib/externalTerminal.ts` — 支持按项目配置启动不同 Shell 的外部终端

### Bug 修复
- **[High]** `externalTerminal.ts` — 外部终端硬编码 powershell，改为根据项目 shell 配置动态选择
- **[Medium]** `Sidebar.tsx` — "外部 PowerShell" 标签改为 "外部终端"，匹配多 Shell 支持

### 其他变更
- 替换应用图标为 folder+shell 风格图标（512x512 PNG → 
px tauri icon` 生成全尺寸）

### 设置系统

#### 2.1 集中设置入口
- 新增 `src/components/SettingsModal.tsx` — 四 Tab 设置弹窗（通用 / 终端主题 / 快捷键 / 命令模板）
- 修改 `src/components/Sidebar.tsx` — Footer 添加齿轮按钮打开设置弹窗

#### 2.2 终端主题预设注册表
- 重写 `src/lib/terminalThemes.ts` — 扩展为 10 套预设配色（Tokyo Night Dark/Light、Dracula、Monokai、Nord、Solarized Dark/Light、One Dark、GitHub Dark/Light）
- 修改 `src/stores/settingsStore.ts` — 新增 `terminalThemeName` 字段，支持 `"auto"`（跟随应用主题）或按 ID 指定
- 修改 `src/components/XTermTerminal.tsx` — 新增 `terminalThemeName` prop，按名称获取主题
- 修改 `src/components/TerminalTabs.tsx` — 从 store 读取 `terminalThemeName` 传递

#### 2.3 快捷键可配置
- 修改 `src/stores/settingsStore.ts` — 新增 `keyboardShortcuts` 字段（`ShortcutAction` → 组合键映射）
- 重写 `src/hooks/useKeyboardShortcuts.ts` — 从 store 读取快捷键替代硬编码，导出 `eventToCombo` 工具函数
- 设置弹窗快捷键 Tab 支持录制模式修改快捷键、恢复默认

#### 2.4 命令模板管理增强
- 设置弹窗命令模板 Tab 支持完整的增删改操作、行内编辑

### Bug 修复
- **[High]** `TerminalTabs.tsx` — 将 New/Templates 按钮移出 `overflow-x-auto` 滚动容器，修复下拉面板被裁剪导致 Templates 按钮"无法点击"的问题，同时保证按钮在标签过多时不会被挤走

### 功能扩展

#### 1.1 命令模板系统
- 新增 `src/stores/templateStore.ts` — 命令模板 Zustand store，支持 SQLite CRUD
- 新增 `src/components/CommandTemplatePanel.tsx` — 终端 Tab 栏内的命令模板下拉面板
- 修改 `src/lib/types.ts` — 新增 `CommandTemplate`、`CreateTemplateInput`、`UpdateTemplateInput` 类型定义
- 支持变量替换：`${projectPath}`、`${projectName}`
- 模板区分全局与项目级，按当前活跃项目自动筛选

#### 1.2 终端主题跟随应用主题
- 新增 `src/lib/terminalThemes.ts` — 提供 dark/light 两套终端配色（Tokyo Night 风格）
- 修改 `src/components/XTermTerminal.tsx` — 新增 `resolvedTheme` prop，主题切换时仅更新颜色不重建终端实例
- 修改 `src/components/TerminalTabs.tsx` — 透传 `resolvedTheme` 至 XTermTerminal

#### 1.3 基础键盘快捷键
- 新增 `src/hooks/useKeyboardShortcuts.ts` — 全局键盘快捷键
  - `Ctrl+Shift+T` 新建终端
  - `Ctrl+W` 关闭当前终端
  - `Ctrl+Tab` / `Ctrl+Shift+Tab` 切换终端标签
- 修改 `src/App.tsx` — 注册 `useKeyboardShortcuts()` hook

#### 1.4 项目/终端状态指示器
- 修改 `src-tauri/src/pty/manager.rs` — 新增 `PtyProcessStatus` 结构体，reader 线程退出时上报进程状态（running/exited/error）
- 修改 `src-tauri/src/commands/terminal.rs` — 新增 `pty_status` command
- 修改 `src-tauri/src/lib.rs` — 注册 `pty_status` handler
- 修改 `src/stores/terminalStore.ts` — 新增 `SessionStatus` 类型，监听 `pty-status-{sessionId}` 事件
- 修改 `src/components/TerminalTabs.tsx` — Tab 标签前显示状态圆点（绿/橙/红）
- 修改 `src/components/Sidebar.tsx` — 项目节点显示聚合状态指示器，使用 `useCallback` 优化

### 审计修复
- **[Critical]** `XTermTerminal.tsx` — 从初始化 `useEffect` 依赖数组移除 `resolvedTheme`，防止主题切换时销毁终端缓冲区
- **[High]** `manager.rs` — `try_wait()` 的 `Err(_)` 分支映射为 `"error"` 而非 `"exited"`
- **[Medium]** `TerminalTabs.tsx` / `Sidebar.tsx` — 状态指示点添加 `role="status"` 和 `aria-label` 无障碍属性
- **[Medium]** `Sidebar.tsx` — `getProjectStatus` 改用 `useCallback` 稳定引用，状态回退使用 `?? "running"`
