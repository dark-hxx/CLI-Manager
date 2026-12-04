# PRD: Tap CLI Adapter 注册表、中断抑制、20 MiB 通用文件上传与模型/强度切换

## 问题背景

1. **CLI 语义硬编码分散**：`apps/web-tap` 在 `SessionView`、`Sidebar`、`Conversation`、`turns`、`completion` 等多处直接硬编码 `"claude"` / `"codex"` 判断，扩展新 CLI（如 Pi、OpenCode、Gemini）成本高且易遗漏。
2. **中断反馈失真与状态卡死**：在 Tap 中断 Claude 会话后，CLI 写入的 `[Request interrupted by user]`（或 `[Request interrupted by user for tool use]`）被解析为新的用户提示气泡，且底部 `"正在思考…"` 未在中断或宿主空闲时立即清除；此外发送按钮与底部左侧中断按钮割裂。
3. **文件上传受限且仅限图片**：浏览器端仅支持 180 KiB 以内图片压缩后经 WS 操作上传，无法上传日志、脚本、PDF、代码包等任意文件，也缺少拖拽上传。
4. **缺少模型与推理强度切换**：在 Tap 对话栏无法查看或切换当前 Claude/Codex 会话使用的模型和推理强度（reasoning effort）。

## 解决方案与验收标准

### 1. 可扩展 CLI Adapter 注册表（`apps/web-tap/src/cliAdapters/`）
- 定义统一 `CliAdapter` 契约与 `getCliAdapter(source)` / `registerCliAdapter(adapter)`，集中托管展示名、缩写、图标键、对话/技能/模型/强度支持标记、中断控制字节（Claude/Codex `\x1b`、通用 `\x03`）、技能前缀、中断行识别、运行时模型/强度解析以及 `/model`、`/effort` 切换指令生成。
- 内置 `claude`、`codex` 与通用 `generic` 适配器，重构 `SessionView`、`Sidebar`、`AgentIcon`、`format`、`completion`、`useComposerCompletion`、`turns`、`Conversation` 统一走注册表。

### 2. 中断折行、运行态同步与发送/中断按钮融合
- `TerminalStatus` 新增可选字段 `activity?: "idle" | "running" | "attention" | "done" | "failed"`（Rust `web-protocol`、Server `ws.rs` 校验、`web_device`/`web_daemon`、桌面端 `useWebDeviceBridge` 监听 `tabStatuses` 推送、Tap `useWorkspace` 持久化）。
- `turns.ts` 识别 `adapter.isInterruptMessage(message)` 时不再开启新 Turn 或用户气泡，而是标记当前活跃 Turn `interrupted = true`；`Conversation.tsx` 将其渲染为轻量状态胶囊并在中断时间戳变化、Turn 标记中断或 `activity` 进入非运行态时立即停止 `"正在思考…"`。
- `Composer.tsx` 移除底部左侧独立中断按钮，按执行态融合右下角主按钮：运行中且无输入时显示停止按钮（`.tap-send.is-stop`）；运行中且有输入时主按钮为发送、左侧紧邻紧凑停止按钮；空闲时为正常发送按钮。

### 3. 20 MiB 通用文件临时中转上传（`terminal.attach_file`）
- Web Server 新增独立 20 MiB 上限路由 `POST /api/attachments/upload`（鉴权 + `device_scope` + 归属与在线校验 + 文件名清洗，受 100 MiB 总量 / 32 文件 / 5 分钟 TTL 配额保护）与一次性设备端下载路由 `GET /api/device/attachments/{uploadId}`（Bearer token 校验，下载后立即删除临时文件），同时保持 `/api/operations` 1 MiB 限额不变。
- 桌面端新增 `web_device_download_staged_attachment` 与 `"terminal.attach_file"` 操作，将流式下载的附件写入 `<cli_manager_data_dir>/attachments/`（20 MiB 上限）并返回按终端 Shell 转义的 `pasteText`。
- Tap `Composer` 与 `Terminal` 支持点击曲别针按钮、Ctrl+V 粘贴及拖拽任意 `<= 20 MiB` 文件；图片显示缩略图与灯箱，非图片文件显示文件信息胶囊；旧主机缺失 `"terminal.attach_file"` 能力时，图片自动回退至 `terminal.attach_image`，非图片给出清晰升级提示。

### 4. 模型与推理强度目录读取与切换（`terminal.models` / `agent_model_catalog_read`）
- Rust 新增只读命令 `agent_model_catalog_read`（本地与 WSL）：
  - Claude 读取 `<config_root>/settings.json` 与可选 `settings.local.json`，解析 `model`、`effortLevel`、`modelSettings`、`modelPicker.options` 与 `env.CLAUDE_CODE_MODEL_CAPABILITIES`（支持带/不带 `[1m]` 后缀匹配），缺失选项时回退 `default`/`opus`/`sonnet`/`haiku`。
  - Codex 读取 `<config_root>/config.toml` 的 `model`、`model_reasoning_effort`、`model_catalog_json`（严格校验 `model_catalog_json` 位于规范化 `config_root` 内，拒绝 `..`、符号链接逃逸与外部文件），回退 `<config_root>/models_cache.json`。
  - **安全红线**：绝不读取或返回 API Key、Auth Token、Base URL、请求头或其他无关环境变量；模型列表上限 100 条。
- 桌面端新增 `webTerminalModels.ts` 经 `"terminal.models"` 暴露给 Tap Web，合并 `session.cliReasoningEffort` 并校验上下文未在等待期间切换。
- Tap Composer 工具栏渲染紧凑模型与推理强度胶囊选择器，选择后发送适配器的切换命令并在运行时不可编辑/执行中禁用。

## 兼容性约束
- `apps/web`（经典 Web）保持 100% 向后兼容；`TerminalStatus.activity` 为可选字段。
- 全仓保留现有文件物理行 `<= 2000` 架构契约，双语（`zh-CN` / `en-US`）与浅/深双主题一致。
