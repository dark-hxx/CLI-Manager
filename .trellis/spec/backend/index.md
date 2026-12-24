# Backend Development Guidelines

> Concrete backend contracts for Rust/Tauri code in this project.

---

## Guidelines Index

| Guide | Description | Status |
|-------|-------------|--------|
| [Extensions Management Contracts](./extensions-management-contracts.md) | MCP/Skills persistence, native apply, secret editing and inventory boundaries | Active |
| [Directory Structure](./directory-structure.md) | Domain/infrastructure owners and namespace-preserving module routes | Active |
| [Backend Code Comment Contracts](./code-comment-contracts.md) | AI 友好的函数注释范围、内容、放置与可执行等价验证 | Active |
| [WebDAV Sync Contracts](./webdav-sync-contracts.md) | WebDAV sync request/response boundaries, size checks, and validation cases | Active |
| [AI Architecture Contracts](../frontend/ai-architecture-contracts.md) | Handwritten Rust/agent/script limits, module boundaries and migration checks | Active |
| [DeepSeek Harness TUI Contracts](./deepseek-tui-contracts.md) | Official host/plugin launch, readonly profile preflight, pinned identity bridge and per-Tab resume boundaries | Active |
| [Terminal Runtime Monitoring Contracts](./terminal-runtime-monitoring-contracts.md) | PTY env keys, shell OSC markers, tab runtime status, and resource growth diagnostics | Active |
| [PTY Daemon Contracts](./pty-daemon-contracts.md) | Detached PtyHost transport, routing control-plane capability, protocol safety, and lifecycle contracts | Active |
| [Terminal Output Scheduling Contracts](./terminal-output-scheduling-contracts.md) | Daemon live-frame budget, cross-terminal xterm fairness, Replay/Reset and ACK ordering | Active |
| [Terminal OSC Color Contracts](./terminal-osc-color-contracts.md) | OSC 10/11 ownership, daemon color frames, local/WSL replies, and SSH filtering | Active |
| [Tauri Updater Contracts](./tauri-updater-contracts.md) | Signed updater config, capabilities, release artifacts, and install/relaunch UX contracts | Active |
| [cc-switch Integration Contracts](./ccswitch-integration-contracts.md) | External SQLite read-only access (sqlx, no rusqlite), secret masking, and per-project settings.json env replacement | Active |
| [History Stats Contracts](./history-stats-contracts.md) | History usage stats payloads, token/cost fields, cache behavior, and frontend normalization | Active |
| [Context Composition Contracts](./context-composition-contracts.md) | 上下文构成的请求边界、父链还原、固定/动态校准、覆盖度与隐私约束 | Active |
| [History Index Contracts](./history-index-contracts.md) | Cached history list, FTS5 search, incremental refresh, failure fallback, and history conversion mutation boundaries | Active |
| [Model Pricing Contracts](./model-pricing-contracts.md) | User-configurable model prices, remote sync, backend cache bridge, and cost calculation authority | Active |
| [CLI Hook Contracts](./cli-hook-contracts.md) | 本地及 SSH Claude/Codex Hook 安装、事件、bridge payload、通知与子 Agent transcript 路由；agy 本机及指定 WSL 发行版的被动 Hook | Active |
| [Codex Goal Hook Contracts](./codex-goal-hook-contracts.md) | Goal 状态映射、旧 Hook 载荷接纳及新旧运行进程兼容验证 | Active |
| [WSL Path Contracts](./wsl-path-contracts.md) | WSL UNC 路径的 Plan 9 限制、wsl.exe 规避方案、路径转换工具签名和安全性 | Active |
| [Project File Command Contracts](./project-file-command-contracts.md) | 项目根目录内文件浏览、读写、复制移动和路径边界校验命令合约 | Active |
| [Terminal Clipboard Image Contracts](./terminal-clipboard-image-contracts.md) | 跨平台图片格式回退、20 MiB/40M 附件预算与终端/SSH 路由 | Active |
| [App Startup Contracts](./app-startup-contracts.md) | 应用启动链路、单实例约束与主窗口唤醒行为 | Active |
| [Crash Reporting Contracts](./crash-reporting-contracts.md) | 独立崩溃日志、未清洁退出标记、脱敏与多进程边界 | Active |
| [Linux Graphics Contracts](./linux-graphics-contracts.md) | WebKitGTK/NVIDIA/Wayland 分级兼容、诊断与 AUR 渠道 | Active |
| [Worktree Isolation Contracts](./worktree-isolation-contracts.md) | Git worktree 并行任务隔离、生命周期和安全边界合约 | Active |
| [Worktree Conflict Resolution Contracts](./worktree-conflict-resolution-contracts.md) | V1.4.2 冲突会话 IPC、草稿/CAS、精确暂存、恢复与索引读取边界 | Active |
| [Git Status Contracts](./git-status-contracts.md) | Git 状态收集三条链路（面板/Replay/WSL）的过滤合约与嵌套子仓库处理 | Active |
| [Command Suggestion Contracts](./command-suggestion-contracts.md) | LLM 命令提示 Tauri command、OpenAI 兼容请求、快速检测、超时与安全回退合约 | Active |
| [App Data Persistence Contracts](./app-data-persistence-contracts.md) | Stable `.cli-manager` data paths, non-destructive legacy store migration, and safe legacy DB recovery | Active |
| [CCS-Compatible Provider Domain Contracts](./ccs-provider-domain-contracts.md) | Planned full provider-domain ownership: CCS-compatible schema, configuration, manual multi-key, Home apply, scope resolver, and import boundaries | Planned |
| [Statusline Contracts](./statusline-contracts.md) | Claude/Codex 状态栏、agy 的隔离预览、可逆配置和真实 TUI 协议 | Active |
| [System Resource Contracts](./system-resource-contracts.md) | CPU 物理核心、逻辑线程与前端展示字段契约；应用内存按提交统计与系统提交压力预警 | Active |
| [Local Path Opening Contracts](./local-path-opening-contracts.md) | WebView 本地路径打开、Rust command 参数与 opener scope 边界 | Active |
| [Desktop Pet File Safety Contracts](./desktop-pet-file-safety-contracts.md) | 桌宠 ID、包清单与受管理目录文件操作的路径安全边界 | Active |
| [SSH Remote Terminal Contracts](./ssh-remote-terminal-contracts.md) | SSH 主机、远程项目、OpenSSH Launch Plan、PTY/daemon、能力路由与同步安全边界 | Active |
| [Web Service Contracts](./web-service-contracts.md) | 独立 Web 服务、认证配对、双 WebSocket、事件回放、SQLite 与 operation 状态机 | Active |
| [SSH Agent Contracts](./ssh-agent-contracts.md) | `cli-manager-ssh-agent`、共享 SSH transport、probe/安装、远端 Hook 配置、spool bridge 与身份边界 | Active |
| [Agent Capability Diagnostics Contracts](./agent-capability-diagnostics-contracts.md) | 精确会话绑定的五 Agent MCP/Skill 发现、健康分层、OpenCode bridge、WSL/SSH 路由与脱敏边界 | Active |

---

## Pre-Development Checklist

Before modifying Rust/Tauri backend code:

- [ ] Read the relevant contract file for the affected module.
- [ ] Keep existing Tauri command signatures stable unless the task explicitly changes the contract.
- [ ] Validate external input at the Rust boundary, not only in the WebView.
- [ ] Run `cd src-tauri && cargo check` after backend changes.
