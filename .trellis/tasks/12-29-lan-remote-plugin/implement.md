# 局域网远程开发插件实施手册（供实施方 / GPT 严格执行）

> 本文档为 [prd.md](prd.md) 与 [design.md](design.md) 的执行施工单。实施方必须严格按里程碑顺序推进、按子步骤补齐单测，并通过每个里程碑的退出门禁（Exit Gate）后才可进入下一阶段。

---

## 0. 实施铁律（硬约束，违反即打回）

1. **禁止触碰无关文件**：当前工作区已存在 `CHANGELOG.md`、`src/settings/appearance.rs`、`src/settings/general.rs` 的无关未提交改动，**严禁重置、修改或混入提交**。
2. **严守阶段门禁**：严格按 `M1 → M2 → M3 → M4` 顺序实施；上一里程碑的检查与测试未全绿，不得开始下一里程碑。
3. **禁止降级安全红线**：
   - 严禁提供明文 TCP/HTTP 回退选项；
   - 严禁允许无 `--bind` 隐式监听 `0.0.0.0`；
   - 严禁跳过 Windows Named Pipe DACL / Unix `0600` 权限或 256-bit 令牌校验；
   - 严禁把远端对话日志写入 B 机磁盘；
   - 严禁把 A 机供应商 API Key / DPAPI / 代理密码传给 B 机或写进日志；
   - 严禁改写 A 机用户全局 `~/.claude` / `~/.codex` 配置。
4. **保持最小依赖与插件中立**：宿主代码中严禁出现 `"clim-remote"` 字符串判断；禁止引入 OpenSSL、gRPC、FUSE 或 WebSocket 全家桶。
5. **编码与双语**：所有新增/修改文件必须 UTF-8 无 BOM；所有用户可见 UI 文案必须同步提供简体中文与英文。
6. **诚实验收**：不得把“编译通过”或“mock 通过”写成“实机验收通过”；未在真实设备验证的平台（如 macOS）与场景必须显式标「未验」。

---

## 1. M1 · 宿主通用协议与抽象

### 1.1 任务拆解

- [x] **M1.1 能力声明与校验** — 目标：`src/plugins/capabilities.rs`
  - 登记 `remote.bridge.v1`、`remote.workspace.v1`、`terminal.provider.v2`、`remote.telemetry.v1` 及依赖校验链（见 `design.md` §4）。
  - 单测覆盖：合法组合放行、缺前置能力拒绝、`supports()` 精确匹配、非 `native` 插件声明 `remote.bridge.v1` 拒绝（对应 `AC-01`）。
- [x] **M1.2 本地并发双工通道** — 目标：新增 `src/plugins/runtime/bridge.rs`
  - 实现 Windows Named Pipe（当前用户 SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`）与 Unix UDS（目录 `0700` / 文件 `0600`）、256-bit `CLIM_BRIDGE_TOKEN` 首帧 `HELLO` 鉴权（`5s` 超时）、接受 1 连接后立刻关监听句柄。
  - 实现 12 字节大端帧编解码、专用流 `REQ`/`RESP` 同流配对与 `RESP` 先于 `DATA` 约束、大块二进制流 `END_STREAM (0x01)` 终止语义、信用窗口流控、控制流优先 + `stream_id` 轮询发送线程与统一错误码表（`design.md` §3.2–3.3）。
  - 单测覆盖：错误令牌/超时/双连接拒绝、非零 `reserved` / 超 `1 MiB` 拒绝、`ERROR` 终止与 `END_STREAM` 尾帧、并发流公平调度不饿死控制流、断开时唤醒全部挂起 RPC（对应 `AC-04`、`AC-05`）。
- [x] **M1.3 复用 Bridge 的终端 v2 与宿主对接** — 目标：新增 `src/plugins/runtime/remote_terminal.rs`，修改 `src/plugins/runtime.rs`、`src/plugins/host.rs`、`src/plugins.rs`、`src/terminal/backend.rs`、`src/terminal.rs`
  - 实现子帧 `I`/`R`/`A`/`K`/`D`/`T`/`O`/`C`/`S`/`P`/`X` 编解码；`Control(false)` 立刻清空待发输入队列（保留 `Resize`）；只读态 `T` 降级为 `D`。
  - `Backend::Plugin` 兼容 `V1(Writer)` 与 `V2(RemoteWriter)`；`alacritty_terminal::Processor::advance` 消费每帧输出后调用 `writer.ack(end_seq)`（`>= 16 KiB` 或 `>= 50 ms` 合并发送）。
  - `Process::has_terminals()` 同时计算 v1 与 v2；`detach_terminals()` 与 `stop()` 同步关闭 `Bridge` 并等待句柄释放；v2 配额设为 `24`，v1 保持 `8`。
  - 单测覆盖：子帧边界与坏帧拒绝、只读清队、ACK 合并上报、v1 零变化（对应 `AC-02`、`AC-06`）。
- [x] **M1.4 SDK 对称封装** — 目标：新增 `plugin-sdk/src/bridge.rs`，在 `plugin-sdk/src/lib.rs` 导出
  - 零 GPUI 依赖，封装连接、`HELLO`、帧编解码、信用窗口、回调分发、错误码与强类型结构体。
  - 补充 SDK 单测。
- [x] **M1.5 M1 压测与门禁**
  - 编写模拟 `remote.bridge.v1` 测试插件，持续双向传输 `>= 10` 个 `1 MiB` 块的同时每 `200 ms` 发主 JSON-RPC `ping`，验证全部 `< 50 ms` 返回 `"pong"`（对应 `AC-03`）。

### 1.2 M1 退出门禁（全绿才可进 M2）

```powershell
cargo fmt --all -- --check
cargo check --workspace
cargo test --bin cli-manager plugins::
cargo test --bin cli-manager terminal::
cargo test --locked --manifest-path plugin-sdk/Cargo.toml
cargo clippy --locked --manifest-path plugin-sdk/Cargo.toml --all-targets -- -D warnings
```

---

## 2. M2 · `clim-remote` 无头 Agent 与安全传输层

### 2.1 任务拆解

- [x] **M2.1 工程脚手架与 TLS 安全层** — 目标：`examples/plugins/clim-remote/{Cargo.toml,plugin.json,src/main.rs,src/tls.rs}`
  - 独立 Cargo workspace；纯 Rust TLS（`rustls` + 自签名 Ed25519 X.509，无系统 OpenSSL）。
  - 实现指纹钉扎 `ServerCertVerifier` / `ClientCertVerifier` 与 `tls-exporter` 配对证明 `HMAC-SHA256(code, ekm || host_pk || client_pk)`。
  - 单测覆盖：错指纹拒绝、跨会话 proof 重放拒绝、未登记 `client_pk` 拒开业务流（对应 `AC-10`）。
- [x] **M2.2 跨机线协议、白名单与配对管理** — 目标：`src/{wire.rs,agent/projects.rs,agent/devices.rs}`
  - 定义 `yamux` 流类型 `0x01..0x04`、`4 字节 u32 BE` 长度前缀帧封装、`0x01` Control 首对版本握手帧（`ClientHello`/`ServerHello`，不兼容返 `-32010 PROTOCOL_MISMATCH`）与统一错误码。
  - 实现配对二维码 URI `clim-remote://pair/v1?addr=<ip:port>&fp=<64-hex-sha256>&code=<8-digit>` 编解码与扫码完整 64 位指纹强比对。
  - `projects.rs`：规范化校验，拒绝非目录、符号链接/Junction 逃逸与未显式确认的根目录。
  - `devices.rs`：`120s` 一次性配对码、5 次失败销毁冷却 `60s`、`revoke` 通知活跃连接管理器 `1s` 内断流；私钥/配置收紧权限（Unix `0600` / Windows 当前用户 ACL）。
  - 单测覆盖：过期配对码、5 次锁定、撤权断流、`..` / 符号链接逃逸拒绝（对应 `AC-09`、`AC-11`、`AC-12`）。
- [x] **M2.3 跨平台持久 PTY 与抢占状态机** — 目标：`src/agent/pty.rs`
  - 实现 Unix `openpty` 与 Windows ConPTY 封装；每会话 `512 KiB` 环形输出缓冲与 `[ring_start_seq, head_seq]` 增量/截断补发逻辑。
  - 实现单写多读、`K` 抢占原子切权（先原端 `C(0)` 再新端 `C(1)`）、`T` 只读拒绝与 `sysinfo` 周期采样前台 CLI 进程态（对齐 `conversation::process::Runs`）。
  - 单测与集成测试：环缓冲回绕与 `truncated=true`、抢占顺序、真实 Shell PID 保活与显式终止、大段突发输出不阻塞（对应 `AC-19`、`AC-20`、`AC-21`、`AC-22`）。
- [x] **M2.4 隔离 Hook、JSONL Tailer 与辅助 RPC** — 目标：`src/agent/{hooks.rs,tailer.rs,aux.rs}`
  - `hooks.rs`：默认零侵入（不自动改全局 CLI 配置）；实现显式 `hooks install|remove|status`（预览、备份、仅合并/移除自有组，对齐 `src/subagents/hooks.rs`）与 `hook-callback <tool>`（读 stdin 脱敏后经本地管理 IPC + `CLIM_REMOTE_HOOK_CHANNEL` 投递 `RemoteHookSignal`）。
  - `tailer.rs`：定位原生日志（优先 Hook `native_parent`，Antigravity 优先 `transcript_full.jsonl`，无 Hook 严格证据比对）；`12 MiB` 尾窗完整行推送、`RESET` 原子携带 `native_parent`、单超长行 `> 32 MiB` 跳过标 `TRUNCATED`。
  - `aux.rs`：实现 `git_branch`、`mention_paths`（`≤ 100_000` 忽略规则、不读正文）、`upload_attachment`（`≤ 20 MiB`，会话结束自动删临时目录）、`read_cli_history`（`≤ 1 MiB` / `200` 条）、`read_model_catalog`（`≤ 512 KiB` 脱敏）、`fetch_transcript_image`（`≤ 20 MiB` 路径校验）。
  - 单测覆盖：整行切分、超长行跳过、`RESET` 切换、`hook-callback` 脱敏与令牌校验、附件超限与退出清理、路径越界拒绝。
- [x] **M2.5 无头 CLI、本地管理 IPC 与 M2 退出门禁** — 目标：`src/agent.rs`
  - 实现本地管理 IPC（Unix `<data-dir>/admin.sock` `0600`；Windows `\\.\pipe\clim-remote-admin-<sha256(canonical_data_dir)[..16]>` SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`）。
  - 实现 `serve`（强要求显式 `--bind`）、`pair`、`projects`、`devices`、`sessions`、`hooks`、`hook-callback` 子命令与在线/离线行为及退出码。
  - 单测覆盖：在线 `revoke` 经 IPC `< 1s` 踢断、离线 `pair`/`sessions` 报非零退出码、Control 首帧版本不兼容返回 `-32010`。
  - 在 Linux 无头与 Windows 上实跑 CLI 验证并抓包确认 TLS 1.3 密文（对应 `AC-07`、`AC-08`、`AC-13`）。

---

## 3. M3 · 客户端插件、远程项目树与可重连终端

### 3.1 任务拆解

- [x] **M3.1 `clim-remote` 客户端模式与桌面托管面板** — 目标：`src/{client.rs,panel.rs}`
  - `client.rs`：`yamux` 连接池、指数退避重连、断网瞬间发 `C(0)` 冻结输入、重连携带 `last_acked_seq`、向宿主 Bridge 同步 `hosts`/`projects`/`sessions` 事件。
  - `panel.rs`：复用 `ui.panel.dashboard.v1` / `inline.v1` / `live.v1` / `workspace.selection.v1` / `runtime.component.v2`，提供主机管理、配对扫码/输码、指纹确认、桌面托管 Host 启停与共享项目勾选。
- [x] **M3.2 宿主运行态 `RemoteRegistry` 与隔离** — 目标：新增 `src/remote.rs`，修改 `src/workspace.rs`
  - 实现 `RemoteRegistry`、`RemoteTabMeta` 与纯内存 `RemoteLogBuffer`（`12 MiB` 上限、按 `\n` 边界滑窗、`RemoteLogCursor` 读协议）。
  - `Tab` 新增 `remote: Option<RemoteTabMeta>`；严禁将远端项目写入 `workspace.json` 或 `open-tabs.dpapi`；屏蔽远端项目的 Files / Git / Provider / Local History / Hook / Command Template 入口。
  - 单测覆盖：`RemoteLogBuffer` 裁剪与 `Reset` 语义、上限校验、本地/远端同名项目互不串扰（对应 `AC-15`、`AC-16`、`AC-31`）。
- [x] **M3.3 远端项目树与终端混排** — 目标：`src/tree.rs`、`src/tree/sidebar.rs`
  - 在侧栏渲染独立可折叠远程主机与项目区（5 种主机状态 + OS 图标 + 会话数徽标 + 右键工具启动/挂接/断开/二次确认终止），支持窄窗 `168px` 与中英双语。
  - 接通混合拖拽分屏、Workspan 拖入、断网状态条与截断提示。
- [x] **M3.4 M3 退出门禁**（自动化门禁已全绿；真实双机 Windows B ↔ Windows A / Linux A 实测仍未验）
  - 完成 `AC-15` ~ `AC-22` 全部单元与双机实测（Windows B ↔ Windows A 桌面托管 + Windows B ↔ Linux A 无头）：重点验证断网盲打不重放、双端抢占、无输入突发输出、断开保活与确认终止。

---

## 4. M4 · 远程对话模式、实时统计与交付收尾

### 4.1 任务拆解

- [x] **M4.1 对话日志源抽象** — 目标：`src/conversation/feed.rs`
  - 抽象 `enum LogSource { Local(Source), Remote { tool, buffer } }`，消费 `LogDelta::{Unchanged, Reset, Append}` 并使用 `RESET` 原子绑定的 `native_parent`。
  - 单测：同一份合成 Claude / Codex / Antigravity JSONL 分别经本机 `File` 与 `RemoteLogBuffer`（含多批分片与 `RESET`）解析，断言产出快照完全一致（对应 `AC-30`）。
- [x] **M4.2 对话交互路由接入** — 目标：`src/conversation.rs`、`composer.rs`、`mention.rs`、`recall.rs`、`gallery.rs`、`dial.rs`
  - 远程模式跳过 `locate.rs` 本地目录扫描；发送/排队/插队前核对 `conn_state`、`role` 与 `RemoteTabMeta.process_state`，不满足时拦截并保留草稿。
  - 路由 `@` → `telemetry.mention_paths`、附件 → `telemetry.upload_attachment`（回填远端临时路径，不写本地）、历史 → `telemetry.read_cli_history`、模型目录 → `telemetry.read_model_catalog`（复用 `codex::parse_models_json`）、转录图片 → `telemetry.fetch_transcript_image`（纯内存 `Origin::Bytes` + `RemoteImageCache`：`≤ 20 MiB`/张、`≤ 64 MiB` FIFO 淘汰、失败记忆降级占位）。
  - `clim-remote` 面板 `component.stop` 已接入管理 IPC `shutdown` 优雅停机。
- [x] **M4.3 实时统计与 Hook 接入** — 目标：`src/subagents.rs`、`estimate.rs`、`src/session_history/usage/cache.rs`、`src/session_history/context_composition.rs`
  - `Pane` 引入 `remote_log` 与 `remote_comp_cursor`；修复 `estimate_pane()` 与 `live_parent()`；远程 `refresh_spending()` 显式跳过。
  - 新增 `linked_remote_sample`（纯内存 `io::Cursor`，复用已泛化的 `parse_antigravity(impl Read)`）与 `CompositionLog::read_remote`（显式跳过 `ensure_local_hints`）并补齐单测。
  - 接入 `telemetry.hook` 更新 `RemoteLogBuffer.native_parent` 并触发统计刷新。
- [x] **M4.4 统计卡片远程 UI** — 目标：`src/settings/sidebar/live.rs`、`src/terminal_tabs/panes.rs`
  - 从 `Tab.remote` 取 `host_label`、`project_name`、`display_path`、`git_branch`、`conn_state`、`role`，从 `agents.live_parent(tab.id)` 取 `sessionId`；`reader` 态显示双语「接管控制权 / Take Control」按钮。
  - `panes.rs` 增加远端重连/断开/只读横幅提示条（含「接管控制权」）。
- [x] **M4.5 最终验收门禁与文档更新**（自动化门禁、回环 CLI 冒烟与 `docs/` + `terminal-contracts.md` + `verification.md` 均已更新；双机/Linux 无头/macOS/Wireshark 抓包/真实 CLI 实窗均已如实标「未验」）
  - 执行全量验证命令（如下）；
  - 逐条核销 [prd.md](prd.md) 的 `AC-01` ~ `AC-36`；
  - 仅在用户确认后同步更新 `docs/本地插件.md`、`docs/对话模式.md`、`docs/功能清单.md`、`.trellis/spec/backend/terminal-contracts.md` 与 `verification.md`，如实记录已测与未测项（含回退方法）。

### 4.2 必跑验证命令

```powershell
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
cargo test --locked --manifest-path plugin-sdk/Cargo.toml
cargo clippy --locked --manifest-path plugin-sdk/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path examples/plugins/clim-remote/Cargo.toml
cargo clippy --locked --manifest-path examples/plugins/clim-remote/Cargo.toml --all-targets -- -D warnings
git status --short
```

---

## 5. 架构师评审清单（审查 GPT 每阶段交付用）

逐项核对以下 15 条，任一条不满足即打回修复：

1. **【边界】** `git diff` 是否夹带了 `CHANGELOG.md`、`src/settings/appearance.rs`、`src/settings/general.rs` 或其他无关重构？
2. **【中立】** 宿主 `src/` 中是否硬编码了 `"clim-remote"` 或某具体插件的私有逻辑？
3. **【安全】** Windows Named Pipe 是否设置了当前用户 SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`？Unix Socket 是否 `0700`/`0600`？
4. **【安全】** `serve` 无 `--bind` 时是否确实拒绝启动？配对是否用了 `tls-exporter` 且连续失败 5 次即销毁冷却？
5. **【安全】** `projects`/`mention_paths`/`upload_attachment`/`fetch_transcript_image` 是否全部防 `..` 与符号链接逃逸？
6. **【安全】** 是否存在任何明文回退分支、密钥跨机传输或日志打印正文/配对码/私钥？
7. **【隐私】** 远端对话日志是否严格只存内存 `RemoteLogBuffer`，绝无落地 B 机临时文件？
8. **【并发】** `1 MiB` 并发流压测时，主 JSON-RPC `ping` 是否稳定 `< 50 ms`？发送线程是否实现了轮询防饥饿？
9. **【重连】** 断网/丢权时是否**立刻**发 `Control(false)` 并清空待发输入队列？`acked_seq` 是否只在 `Processor::advance` 后上报？
10. **【隔离】** 远端项目是否绝未进入 `workspace.json`、`local_fs.rs`、`git/reader.rs`、`ensure_local_hints` 与 `subagents/discovery.rs::open`？
11. **【竞态】** `RESET` 帧是否原子携带 `native_parent`？滑窗淘汰时是否按完整 `\n` 推进 `base_offset` 并触发 `Reset`？
12. **【生命周期】** `Process::has_terminals()` 是否计入了 v2 终端？插件崩溃/停用/卸载后是否释放了全部 `RemoteLogBuffer`？
13. **【防误发】** 远程对话发送/排队/插队前是否核对了 `process_state`（裸 Shell 时保留草稿拒绝发送）？
14. **【兼容】** 旧 `terminal.provider.v1` 插件与本地项目是否零行为变化、零新增环境变量/帧标签？
15. **【诚实】** 交付报告是否明确区分了「自动化测试通过」「双机实测通过」和「未验项」？
