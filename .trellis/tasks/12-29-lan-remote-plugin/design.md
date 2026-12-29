# 局域网远程开发插件与宿主通用远程扩展协议：技术设计

> 状态：实施前定稿技术设计（对应 [prd.md](prd.md)，施工顺序与门禁见 [implement.md](implement.md)）。本文档定义精确协议帧、错误码、核心 Rust 类型、状态机、跨平台架构与 B 机宿主逐文件改造方案，**不代表任何代码已实现**。

---

## 1. 状态与源码核实依据

所有接口设计均基于当前仓库 `clim-gpui`（v1.5.13）已核实的真实入口：

| 领域 | 已核实入口文件 | 关键现状（约束本设计） |
| --- | --- | --- |
| 插件能力与运行时 | [capabilities.rs](../../../src/plugins/capabilities.rs)、[host.rs](../../../src/plugins/host.rs)、[runtime.rs](../../../src/plugins/runtime.rs)、[plugins.rs](../../../src/plugins.rs) | `MAX_FRAME = 64 KiB`、单请求串行、无推送；`START_TIMEOUT = 5s`、`PING_TIMEOUT = 2s`、`STOP_TIMEOUT = 1s`；`Process::terminals` 上限 `8`；`probe_due()` 依赖 `has_terminals()`；`stop()` 须等终端句柄归零。 |
| 插件终端流 | [terminal.rs](../../../src/plugins/runtime/terminal.rs)、[backend.rs](../../../src/terminal/backend.rs)、[terminal.rs](../../../src/terminal.rs) | `terminal.provider.v1` 每标签起独立子进程，`--clim-terminal-v1 <cmd> <cols> <rows>`；帧头 5 字节；输出线程直接调 `alacritty_terminal::vte::ansi::Processor::advance`。 |
| 工作区与项目树 | [workspace.rs](../../../src/workspace.rs)、[model.rs](../../../src/model.rs)、[tree.rs](../../../src/tree.rs)、[local_fs.rs](../../../src/local_fs.rs)、[wsl.rs](../../../src/wsl.rs) | 工作区 `VERSION = 11`；`Project.path` 强假设本地或 WSL UNC 路径；`TreeRow` 由 `prefs.folders`/`prefs.projects` 构造；`Tab` 持有 `project: u64`、`source`、`chat`。 |
| 对话模式与进程识别 | [conversation.rs](../../../src/conversation.rs)、[feed.rs](../../../src/conversation/feed.rs)、[locate.rs](../../../src/conversation/locate.rs)、[process.rs](../../../src/conversation/process.rs) | `Feed::poll` 直接开本机 `Source::open_log()`，按 `WINDOW = 12 MiB` / `CHUNK = 4 MiB` / `LINE = 32 MiB` 读整行并检查 `self.log.conflicted()`；`process::Runs` 为 `Own` / `Host(u32)` / `Other(Tool)` / `Nothing`。 |
| 统计、上下文与 Hook | [subagents.rs](../../../src/subagents.rs)、[bridge.rs](../../../src/subagents/bridge.rs)、[discovery.rs](../../../src/subagents/discovery.rs)、[estimate.rs](../../../src/subagents/estimate.rs)、[cache.rs](../../../src/session_history/usage/cache.rs)、[context_composition.rs](../../../src/session_history/context_composition.rs)、[live.rs](../../../src/settings/sidebar/live.rs)、[metrics.rs](../../../src/settings/sidebar/metrics.rs) | `estimate_pane()` 要求 `pane.source.file` 非空且 `agent_can_link()` 校验本机 `prefs.project`/`agent_root`；`linked_sample` 用文件 `Fingerprint`、`linked_extra_sample` 用文件 `metadata()`；`CompositionLog` 调 `ensure_local_hints` 并用 `File` 续读；`live.rs` 读 `session.cwd`、`session.started` 与 `agents.live_source(tab.id)`。 |
| 插件 SDK | [lib.rs](../../../plugin-sdk/src/lib.rs) | 独立 Cargo 工作区，无 GPUI 依赖；当前仅有 `component` 与 `terminal` 子模块。 |

---

## 2. 核心架构决策（定稿，禁止自行二选一）

1. **`terminal.provider.v2` 直接复用 `remote.bridge.v1` 多路复用流，不再每标签起子进程**：消除最多 24 个纯拷贝字节的冗余中转进程和 Windows `CreateProcessW` 握手开销；以每流信用窗口（终端 `256 KiB`、日志/大块 `512 KiB`）+ 分片（终端 `≤ 64 KiB`）+ 按 `stream_id` 轮询调度防止队头阻塞。`v1` 插件原路径零改动。
2. **B 机远程日志采用纯内存有界 `RemoteLogBuffer`（上限 `12 MiB` / 活跃会话）**：遵守 [对话模式.md](../../../docs/对话模式.md) 不写对话正文到本地磁盘的边界；关标签即释放内存。抽象 `LogSource` 与 `PaneBacking` 后，100% 复用既有 `src/cli/`、`timeline.rs`、`context_composition.rs` 与 `usage/`，A 机无需重复维护解析器。
3. **远端项目元数据独立存放于运行态 `RemoteRegistry`（`src/remote.rs`）**：不写入 `workspace.json`（保持 v11 兼容），避免误把远端路径传入 `local_fs.rs` / `files.rs` / `git.rs`。主机配对记录与书签归 `clim-remote` 插件私有目录管理。
4. **跨机传输采用单端口 `TCP + TLS 1.3 (mTLS, Ed25519 自签名证书 + 公钥钉扎) + yamux`**：配对使用 TLS 1.3 `tls-exporter` 通道绑定证明，防 MITM、重放与离线爆破。

---

## 3. 本地并发双工通道设计（`remote.bridge.v1`）

### 3.1 端点建立、鉴权与生命周期

1. 宿主仅对声明 `remote.bridge.v1` 的原生插件创建独占端点：
   - **Windows**：Named Pipe `\\.\pipe\clim-bridge-<pid>-<rand128>`，显式设置仅当前用户 SID 可读写的 DACL，带 `PIPE_REJECT_REMOTE_CLIENTS`。
   - **Unix**：宿主数据目录 `plugins/runtime/`（`0700`）下的 `<pid>-<rand128>.sock`，创建后收紧为 `0600`。
2. 注入环境变量：`CLIM_REMOTE_BRIDGE=<endpoint>`、`CLIM_BRIDGE_TOKEN=<64位hex>`（256-bit 随机令牌）。
3. **双单向认证连接（Windows 同步 Named Pipe 无死锁设计）**：Windows 同步 Named Pipe 句柄会串行化 `ReadFile` 与 `WriteFile`，因此 Windows 与 Unix 统一在同一个 `<endpoint>` 上接受恰好 **2 条**独立单向连接（`dir = 1` Host→Plugin 只写、`dir = 2` Plugin→Host 只读），使 `plugin-sdk` 保持零新增依赖（仅 `std` + `serde` + `serde_json`）。
4. 插件须在 `START_TIMEOUT`（`5s`）内完成两条方向连接并各自发送首帧 `HELLO`（`stream_id=0, kind=1, len=33`，载荷为 `token[32] || dir[1]`，`dir ∈ {1, 2}`，不得重复方向）。
5. 宿主恒定时间校验令牌，分别回空 `HELLO` 后**立即关闭监听句柄**（拒绝任何第 3 条连接）。超时或失败立即终止并按异常回收。
6. 控制面主 JSON-RPC 保持不变（`initialize`、`hostContext`、`executeCommand`、`panelAction`、`ping`、`shutdown`），绝不承载流式数据。

### 3.2 12 字节定长二进制帧头（大端编码）

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                        stream_id (u32 BE)                     |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|   kind (u8)   |  flags (u8)   |         reserved (u16=0)      |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                          len (u32 BE)                         |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                      payload (len bytes)                      |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

- `stream_id`：`0` 为控制/RPC/事件流；奇数由宿主发起；偶数由插件发起。
- `kind`：`1=HELLO`、`2=REQ`、`3=RESP`、`4=EVENT`（仅流 0）、`5=DATA`、`6=WINDOW`（固定 4 字节 `u32 BE` 信用增量）、`7=CLOSE`（可选 4 字节错误码）、`8=CANCEL`。
- `flags`：`0x01=END_STREAM`、`0x02=ERROR`。`reserved` 非零立即断连。
- 单帧 `len <= 1 MiB`（`1_048_576`）；终端 `DATA` 建议分片 `<= 64 KiB`。
- **专用流开辟与结束语义（`stream_id > 0`）**：
  - `REQ` 与对应 `RESP` 必须在**同一个 `stream_id`** 上配对（流内 `id` 可固定为 `0` 或按 `stream_id` 关联），且 `RESP` 必须严格先于任何 `DATA` 帧到达；
  - 若 `RESP` 携带 `error` 或 `flags & ERROR (0x02)`，该流立即结束，不得再发送或期待后续 `DATA` 帧；
  - 大块二进制流（`telemetry.upload_attachment`、`telemetry.fetch_transcript_image`）的最后一个 `DATA` 帧必须置 `flags |= END_STREAM (0x01)`（允许 `len == 0` 的空尾帧携带 `END_STREAM`）；接收方**仅在收到 `END_STREAM` 后**才提交结果或回最终 `RESP`，避免一端发 `CLOSE` 另一端死等 `END_STREAM`。

### 3.3 流控、公平调度与统一错误码

- 初始接收信用窗口：终端流 `256 KiB`；日志/大块传输流 `512 KiB`。消费释放达 `25%` 或距上次 `>= 50 ms` 合并发 `WINDOW`。
- 发送线程按 `stream_id` 队列轮询出帧，`stream_id=0`（控制 RPC / `CANCEL`）优先于 `DATA` 帧。
- 统一错误码（`Bridge` RPC 与 `clim-remote` 跨机 RPC 共用）：

| 数值码 | 符号名 | 触发语义 |
| --- | --- | --- |
| `-32001` | `UNAUTHORIZED` | 令牌、证书或会话鉴权失败 |
| `-32002` | `HOST_OFFLINE` | 目标主机未连接或不可达 |
| `-32003` | `AUTH_REVOKED` | 设备已被被控端撤销，禁止自动重连 |
| `-32004` | `SESSION_NOT_FOUND` | 远端 `session_id` 不存在或已销毁 |
| `-32005` | `READ_ONLY` | 当前控制端为只读态，拒绝写入或终止 |
| `-32006` | `PATH_FORBIDDEN` | 路径越界、非目录、符号链接逃逸或不在白名单 |
| `-32007` | `LIMIT_EXCEEDED` | 超出帧长/文件/路径条数/并发终端配额上限 |
| `-32008` | `PAIR_LOCKED` | 配对连续失败 5 次，进入 60s 冷却 |
| `-32009` | `PAIR_EXPIRED` | 配对码已过期或已使用 |
| `-32010` | `PROTOCOL_MISMATCH` | 宿主/插件/Agent 协议版本不兼容 |
| `-32011` | `CLI_NOT_RUNNING` | 远端前台 CLI 已退出，拒绝对话发送 |
| `-32012` | `INTERNAL` | 内部 I/O 或平台错误（仅返回脱敏短错误） |

---

## 4. 三大通用业务协议详细定义

能力依赖链（`src/plugins/capabilities.rs` 强校验）：
- `remote.bridge.v1` → `requires`: `host.context.v1`（仅 `native`）
- `remote.workspace.v1` → `requires`: `remote.bridge.v1`, `host.services.v1`
- `terminal.provider.v2` → `requires`: `remote.bridge.v1`（可与 `terminal.provider.v1` 共存）
- `remote.telemetry.v1` → `requires`: `remote.bridge.v1`, `remote.workspace.v1`, `terminal.provider.v2`

### 4.1 `remote.workspace.v1`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteOs { Linux, Macos, Windows, Other }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteHostState { Offline, Connecting, Online, AuthRevoked, Incompatible }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHost {
    pub host_id: String,           // 1..=64 ASCII [a-zA-Z0-9._-]
    pub label: String,             // 单行 ≤ 80 字节
    pub endpoint_hint: String,     // 仅显示用，例如 "192.168.1.20:7420"
    pub state: RemoteHostState,
    pub os: RemoteOs,
    pub arch: String,
    pub fingerprint_short: String, // 公钥 SHA-256 前 16 hex
    #[serde(default)]
    pub error: Option<String>,     // 单行 ≤ 200 字节
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTool { pub id: String, pub label: String, pub is_cli: bool }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSessionSummary {
    pub session_id: String,
    pub remote_project_id: String,
    pub tool: String,
    pub role: String,       // "writer" | "reader" | "detached"
    pub connected: bool,
    pub created_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProject {
    pub host_id: String,
    pub remote_project_id: String,
    pub name: String,
    pub display_path: String, // 远端 OS 原生格式，严禁喂给 local_fs / std::fs
    pub available_tools: Vec<RemoteTool>,
    pub active_sessions: Vec<RemoteSessionSummary>,
}
```

Stream 0 方法与事件：`workspace.list_hosts`（上限 `64` 台）、`workspace.list_projects`（单主机上限 `512` 项）、`workspace.connect_host`、`workspace.disconnect_host`、`workspace.terminate_session`（仅二次确认后调用），以及插件主动推送 `EVENT`：`workspace.hosts_changed`、`workspace.projects_changed`、`workspace.sessions_changed`。全部字符串字段经 `contributions::label` 过滤控制字符。

### 4.2 `terminal.provider.v2`

宿主在 `remote.bridge.v1` 分配奇数 `stream_id`，首帧 `REQ("terminal.open")`（参数不进进程 `argv`）：

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum TerminalOpenMode {
    Spawn { tool: String, #[serde(default)] resume_native_id: Option<String> },
    Attach { session_id: String, #[serde(default)] last_acked_seq: u64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOpenReq {
    pub host_id: String,
    pub remote_project_id: String,
    pub mode: TerminalOpenMode,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOpenResp {
    pub session_id: String,
    pub start_seq: u64,
    pub truncated: bool,
    pub writable: bool,
    pub conn_state: String, // "connected" | "reconnecting" | "disconnected"
    pub tool: String,
}
```

流内 `DATA` 子帧首字节标签：

| 方向 | 标签 | 载荷 | 语义 |
| --- | --- | --- | --- |
| 宿主 → 插件 | `b'I'` | `raw_bytes`（`1..=65536`） | 输入；只读态拒绝入队 |
| 宿主 → 插件 | `b'R'` | `cols: u16 BE, rows: u16 BE` | 尺寸变更（拒绝 0） |
| 宿主 → 插件 | `b'A'` | `acked_seq: u64 BE` | `Processor::advance` **消费完**后合并上报（`>= 16 KiB` 或 `>= 50 ms`） |
| 宿主 → 插件 | `b'K'` | 空 | 显式请求接管写权 |
| 宿主 → 插件 | `b'D'` | 空 | 断开并保留远端 PTY |
| 宿主 → 插件 | `b'T'` | 空 | 显式终止远端进程；只读态降级为 `b'D'` |
| 插件 → 宿主 | `b'O'` | `seq: u64 BE` + `raw_bytes` | 输出字节（`seq` 为块**末尾**单调偏移） |
| 插件 → 宿主 | `b'C'` | `0u8` / `1u8` | `0` 只读（立刻清空宿主待发输入，保留 `Resize`），`1` 可写 |
| 插件 → 宿主 | `b'S'` | JSON `{ connState, role, truncated, reason? }` | 连接/控制权状态更新 |
| 插件 → 宿主 | `b'P'` | JSON `{ state: "own"\|"host"\|"other"\|"nothing"\|"unknown", otherTool? }` | 远端前台 CLI 进程态（对齐 `conversation::process::Runs`） |
| 插件 → 宿主 | `b'X'` | `exit_code: i32 BE` | 远端进程实际退出（随后发 `CLOSE`） |

配额：单插件默认并发上限 `24`（仍计入窗口总 `32` 标签上限）。

### 4.3 `remote.telemetry.v1`

#### 1) 原始 JSONL 增量订阅流（原子绑定 `native_parent`）

宿主开辟独立奇数 `stream_id`，发 `REQ("telemetry.subscribe_log")`：
`LogSubscribeReq { host_id, session_id, tool, native_hint }` → 应答 `LogSubscribeResp { accepted: bool, active_file_id: Option<u64>, native_parent: Option<String> }`。

后续插件推送 `DATA` 帧格式（**修正竞态设计**：将 `native_parent` 原子打包进 `RESET` 帧，彻底避免 Hook 事件与日志流到达乱序导致的 `Feed::log.conflicted()` 误报）：

- **常规增量帧**（`flags & 0x01 == 0`）：
  `[flags: u8][file_id: u64 BE][offset: u64 BE][raw_jsonl_utf8_bytes...]`
- **重置/首屏/切换帧**（`flags & 0x01 != 0`, `RESET`）：
  `[flags: u8][file_id: u64 BE][offset: u64 BE][parent_len: u16 BE][native_parent_utf8][raw_jsonl_utf8_bytes...]`

字段说明：`flags` 的 `0x01=RESET`、`0x02=TRUNCATED`（超过 `12 MiB` 尾窗裁剪或单超长行 `> 32 MiB` 在 A 机被跳过）；所有下发字节仅包含以 `\n` 结尾的完整行，单批 `<= 512 KiB`。

#### 2) 脱敏 Hook 事件（Stream 0 `EVENT("telemetry.hook")`）

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHookSignal {
    pub host_id: String,
    pub session_id: String,
    pub tool: String,
    pub kind: String,   // 一一对应 src/subagents/bridge.rs::Kind（12 类）
    pub parent: String, // 原生会话 ID（经 valid_live_id 校验）
    pub switched: bool, // 同进程 /clear 或 /resume
    pub sent_ms: u64,
}
```

严禁携带 Prompt 正文、工具参数或任意文件路径。

#### 3) 辅助 RPC

| 通道 | 方法 | 请求 | 响应 / 硬上限 |
| --- | --- | --- | --- |
| Stream 0 `REQ` | `telemetry.git_branch` | `{ hostId, remoteProjectId }` | `{ branch: Option<String> }`（单行 ≤ 128 字节） |
| Stream 0 `REQ` | `telemetry.mention_paths` | `{ hostId, remoteProjectId, prefix, limit }` | `{ paths: String[], truncated: bool }`（相对路径，上限 `100_000` 条） |
| 独立流 `REQ`+`DATA` | `telemetry.upload_attachment` | 首帧 `{ hostId, sessionId, kind, name, mime, size }` + 二进制块 | `{ remotePath: String }`（单文件 `≤ 20 MiB`，写入会话专属临时目录，会话结束后删除） |
| Stream 0 `REQ` | `telemetry.read_cli_history` | `{ hostId, sessionId, limit }` | `{ entries: String[] }`（尾窗 `≤ 1 MiB`、最多 `200` 条） |
| Stream 0 `REQ` | `telemetry.read_model_catalog` | `{ hostId, sessionId, tool }` | `{ rawJson: String }`（`≤ 512 KiB`，剥离任何凭据字段） |
| 独立流 `REQ`→`DATA` | `telemetry.fetch_transcript_image` | `{ hostId, sessionId, refKey }` | 图片原始二进制流（单图 `≤ 20 MiB`，B 机复用 `64 MiB` 总缓存上限） |

### 4.4 B 机内存缓冲区 `RemoteLogBuffer` 精确结构与读协议

定义于 `src/remote.rs`，按活跃远程会话共享 `Arc<RwLock<RemoteLogBuffer>>`（**严禁落盘**）：

```rust
pub(crate) const REMOTE_LOG_MAX_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct RemoteLogCursor {
    pub generation: u64,
    pub offset: u64,
}

pub(crate) enum LogDelta {
    Unchanged,
    Reset { native_parent: String, truncated: bool, lines: Vec<u8>, more: bool },
    Append { lines: Vec<u8>, more: bool },
}

pub(crate) struct RemoteLogBuffer {
    pub tool: Tool,
    pub native_parent: String,
    pub file_id: u64,
    pub generation: u64,   // 每次 RESET 递增
    pub base_offset: u64,  // bytes[0] 对应的逻辑字节偏移
    pub end_offset: u64,   // 已入队末尾的逻辑字节偏移
    pub truncated: bool,
    bytes: Vec<u8>,        // 仅存完整 '\n' 结尾行，长度 ≤ REMOTE_LOG_MAX_BYTES
}
```

- **裁剪规则**：`push_append` 若导致 `bytes.len() > REMOTE_LOG_MAX_BYTES`，从头部查找第一个 `\n` 使剩余字节 `<= REMOTE_LOG_MAX_BYTES`，执行 `bytes.drain(..cut)`、`base_offset += cut as u64`、`truncated = true`。若单行超过 `12 MiB` 则跳过该行并置 `truncated = true`。
- **并发读取规则**：`read_since(&self, cursor: &mut RemoteLogCursor, max_bytes: usize) -> LogDelta`：
  - `cursor.generation == self.generation && cursor.offset == self.end_offset` → `Unchanged`；
  - `cursor.generation != self.generation || cursor.offset < self.base_offset || cursor.offset > self.end_offset` → 从 `base_offset` 起最多取 `max_bytes` 完整行返回 `Reset`，更新 `cursor`；
  - 否则从 `cursor.offset - base_offset` 起最多取 `max_bytes` 完整行返回 `Append`，更新 `cursor`。

---

## 5. 跨机传输协议与状态机（`clim-remote` Client ↔ Agent）

### 5.1 TLS 1.3 (mTLS) + Ed25519 指纹钉扎

- A/B 机各持久化 32 字节 Ed25519 私钥（Unix `0600` / Windows 当前用户 SID ACL），运行时生成自签名 Ed25519 X.509 证书。
- 自定义 `rustls` `ServerCertVerifier` / `ClientCertVerifier`：常规 mTLS 直接精确比对已钉扎 32 字节公钥；配对模式允许未登记 `client_pk` 连入临时配对通道，但**业务流在配对完成前一律拒绝打开**。

### 5.2 `tls-exporter` 通道绑定配对流程

1. A 机生成 8 位随机配对码 `code`（`ttl = 120s`, `attempts = 0`, `max_attempts = 5`），二维码与复制串使用唯一 URI 格式：
   `clim-remote://pair/v1?addr=<ip:port>&fp=<64-hex-sha256>&code=<8-digit>`。
2. B 机建立 TLS 1.3 连接并核对证书指纹（扫码**强制硬比对完整 64 位 SHA-256 指纹**；手输 `addr` + `code` 时在界面展示 16 位指纹前缀供人工确认），双方导出：
   `ekm = tls_exporter("EXPORTER-clim-remote-pair-v1", "", 32)`。
3. B 机发送 `PairReq { client_pk, device_name, proof = HMAC-SHA256(code, ekm || host_pk || client_pk) }`。
4. A 机恒定时间校验 `proof`：过期返回 `PAIR_EXPIRED`；失败 `attempts += 1`，满 5 次销毁配对会话并冷却 `60s` 返回 `PAIR_LOCKED`；成功立刻销毁配对码，原子写入 `devices.json` 并回 `PairResp { ok: true, host_id, host_label }`。
5. 断开临时连接，B 机保存 `(host_id, endpoint, host_pk)` 并立即以严格 mTLS 重连。

### 5.3 `yamux` 逻辑流分类与帧封装

每条新建 `yamux` 子流的首字节固定为流类型，之后所有消息统一采用 **4 字节 `u32 BE` 长度前缀 + 载荷**（单帧 `len <= 1 MiB`）：

- `0x01` Control（单条长流 RPC + 事件）：建立后首对消息必须为版本握手帧：
  - B → A：`ClientHello { protocol_version: 1, device_name }`
  - A → B：`ServerHello { protocol_version: 1, host_id, host_label, os, arch }`
  - 若 `protocol_version` 不兼容，A 机立即返回错误码 `-32010 PROTOCOL_MISMATCH` 并关闭连接；B 机将主机状态置为 `incompatible`，不自动重连重试。
- `0x02` Terminal：复用 §4.2 子帧语义（`I`/`R`/`A`/`K`/`D`/`T`/`O`/`C`/`S`/`P`/`X`），每条子帧同样以 `u32 BE` 长度前缀封装。
- `0x03` LogTail：复用 §4.3 增量 JSONL 帧格式（`RESET` 帧原子携带 `native_parent`）。
- `0x04` Bulk：单次大二进制传输（`upload_attachment` / `fetch_transcript_image`），首帧 JSON 元数据，后续二进制分块，末帧附结束标记。

### 5.4 终端断线重连与控制权状态机

```text
                                 open(Spawn / Attach)
  [Disconnected] ──────────────────────────────────────────────────► [Connecting]
        ▲                                                                 │
        │ auth_revoked /                                                  │ RESP ok
        │ explicit D / T                                                  ▼
        │                                             ┌──────► [Attached: Writer] ◄──┐
        │                                             │            │          │      │
        │                                  K accepted │  C(0)/抢占  │          │ TCP断│
        │                                             │            ▼          │      │
        │                                             │   [Attached: Reader]  │      │
        │                                             │            │          │      │
        │                                             │            │ TCP断    │      │
        │                                             │            ▼          ▼      │
        │                                             │        [Reconnecting] ───────┘
        │                                             │         (立即发 C(0) 冻结写入
        │                                             │          并清空在途未发按键)
        │                                             │            │
        │                                             │            │ 携带 last_acked_seq 重连
        │                                             │            ▼
        │                                             └──── [Resumed 补发增量/截断标记]
        │                                                                 │
        └──────────────────── 收到 X(exit_code) / session 已销毁 ◄────────┘
```

- **环形缓冲补发**（A 机每会话 `512 KiB`，区间 `[ring_start_seq, head_seq]`）：`last_acked_seq` 落在区间内发增量且 `truncated=false`；`< ring_start_seq` 或 `> head_seq` 发当前全量缓冲且 `truncated=true`。
- **多端抢占**：`Reader` 发 `K` → A 机校验设备有效 → 先向原 `Writer` 发 `C(0)` 与 `S(role="reader")` 并原子切换 `writer_device_id` → 再向新端发 `C(1)` 与 `S(role="writer")`。

---

## 6. B 机宿主逐文件改造方案（精确到模块与钩子）

| 里程碑 | 文件（新增 / 修改） | 具体改动 | 明确不改 |
| --- | --- | --- | --- |
| M1 | `src/plugins/capabilities.rs`（改） | 登记 4 个能力名与依赖校验；`supports()` 放行。 | 既有 v1 能力语义与老包校验。 |
| M1 | `src/plugins/runtime/bridge.rs`（新） | Named Pipe/UDS 创建、DACL/0600、token 握手、12 字节帧、信用窗口、公平调度、RPC/EVENT 分发、`has_terminals()` 查询。 | 主 JSON-RPC `64 KiB` 限制。 |
| M1 | `src/plugins/runtime/remote_terminal.rs`（新） | 复用 `bridge.rs` 的 `RemoteWriter`/`RemoteReader`、子帧 `I`/`R`/`A`/`K`/`D`/`T`/`O`/`C`/`S`/`P`/`X`、`Control(false)` 清队、`acked_seq` 合并上报（`16 KiB` 或 `50 ms`）。 | `runtime/terminal.rs` 的 v1 子进程路径。 |
| M1 | `src/plugins/runtime.rs`、`host.rs`、`plugins.rs`（改） | 启动声明 `remote.bridge.v1` 插件时挂 `Bridge`；`open_remote_terminal` 配额 `24`；`has_terminals()` 同时检查 v1+v2；`exited()`/`detach_terminals()`/`stop()` 同步关闭 `Bridge` 并等待终端句柄释放。 | 普通插件启停与健康检查流程。 |
| M1 | `src/terminal/backend.rs`、`terminal.rs`（改） | `Backend::Plugin` 区分 `V1(Writer)` / `V2(RemoteWriter)`；`Processor::advance` 消费输出后调用 `writer.ack(end_seq)`；暴露 `conn_state()`/`role()`/`process_state()`/`take_control()`。 | `Backend::Local` 与 Windows ConPTY。 |
| M3 | `src/remote.rs`（新） | `RemoteRegistry`、`RemoteHost`、`RemoteProject`、`RemoteSessionSummary`、`RemoteTabMeta`（含 `host_label`/`project_name`/`display_path`/`git_branch`/`process_state`）、`RemoteLogBuffer` 与 `RemoteLogCursor`。 | 不写入 `workspace.json`，不调 `local_fs.rs`。 |
| M3 | `src/workspace.rs`（改） | `Workspace` 持 `remote: RemoteRegistry`；`Tab` 加 `remote: Option<RemoteTabMeta>`；屏蔽远端项目的 `files`/`git`/`local_history`/`provider`/`hook` 入口；不写入重启恢复快照。 | 本地 `Tab` 与 `open-tabs.dpapi` 逻辑。 |
| M3 | `src/tree.rs`、`src/tree/sidebar.rs`（改） | 独立可折叠远程主机/项目区，显示 OS/状态/会话数徽标与右键远端工具启动/断开/终止菜单。 | 本地项目拖放排序与目录树。 |
| M4 | `src/conversation/feed.rs`、`locate.rs`、`mod.rs`（改） | 抽象 `enum LogSource { Local(Source), Remote(Arc<RwLock<RemoteLogBuffer>>) }`；远程模式消费 `LogDelta` 并绑定 `RESET` 带来的 `native_parent`；跳过 `locate.rs` 本地目录扫描；发送前核对 `RemoteTabMeta.process_state`，非 `Own`/`Host` 拦截并保留草稿。 | `src/cli/` 日志解析器与 `timeline.rs`。 |
| M4 | `src/conversation/{mention,composer,gallery}.rs`（改） | 远程分支路由到 `mention_paths`、`upload_attachment`、`read_cli_history`、`read_model_catalog`、`fetch_transcript_image`。 | 本地分支读写路径。 |
| M4 | `src/subagents.rs`、`estimate.rs`、`bridge.rs`（改） | `Pane` 引入 `PaneBacking::Local(Source) \| PaneBacking::Remote(RemoteLogBinding)`；`estimate_pane()` 与 `agent_can_link()` 对 `Remote` 分支按 `tab.live()` 与 `(host_id, session_id)` 校验，不再要求 `pane.source.file` 非空或查 `prefs.project`/`agent_root`；接入 `RemoteHookSignal`。 | 本地子代理发现与文件校验。 |
| M4 | `src/session_history/usage/{cache,extra}.rs`、`context_composition.rs`（改） | 新增 `linked_remote_sample`（使用 `remote_stamp: Option<(u64, u64)>` 替代文件 `Fingerprint`，抽出 `parse_antigravity_reader<R: Read>`）与 `CompositionLog::read_remote(&mut self, buf, current)`（跳过 `ensure_local_hints`）。 | 本机文件解析与指纹校验。 |
| M4 | `src/settings/sidebar/{live,metrics}.rs`（改） | 远程标签从 `Tab.remote` 取 `host_label`/`project_name`/`display_path`/`git_branch`/`conn_state`/`role`，从 `agents.live_parent(tab.id)` 取 `sessionId`；提供「接管控制权」按钮。 | 本地统计卡片与截图逻辑。 |

---

## 7. `plugin-sdk/` 与 `clim-remote` 模块设计

### 7.1 `plugin-sdk/src/bridge.rs`（新增，零 GPUI 依赖）

封装 `CLIM_REMOTE_BRIDGE` / `CLIM_BRIDGE_TOKEN` 建连与 `HELLO` 握手、12 字节帧编解码、信用窗口、按 `stream_id` 分发回调、RPC 请求/应答/事件与统一错误码，并导出 `workspace`、`terminal_v2`、`telemetry` 对称类型。

### 7.2 `examples/plugins/clim-remote/` 目录结构

```text
examples/plugins/clim-remote/
├── Cargo.toml           # 独立 Cargo workspace，纯 Rust TLS（rustls + ed25519-dalek + yamux + tokio），无 OpenSSL 依赖
├── plugin.json          # 声明 remote.bridge.v1 / remote.workspace.v1 / terminal.provider.v2 / remote.telemetry.v1
│                        # 以及 ui.panel.dashboard.v1 / inline.v1 / live.v1 / runtime.component.v2 / workspace.selection.v1
└── src/
    ├── main.rs          # 双模式分发：无 --agent 走插件 RPC+Bridge，带 --agent 走无头 CLI
    ├── wire.rs          # 跨机帧、yamux 流类型 0x01..0x04、配对证明与统一错误码
    ├── tls.rs           # Ed25519 自签名证书、自定义指纹钉扎 Verifier、tls-exporter
    ├── agent.rs         # 无头 CLI 子命令（serve/pair/projects/devices/sessions/hooks/hook-callback）与本地管理 IPC
    ├── agent/
    │   ├── pty.rs       # Unix openpty / Windows ConPTY + 512 KiB 环形缓冲 + 抢占状态机 + sysinfo 进程态
    │   ├── projects.rs  # projects.json 白名单规范化校验（防 .. 与符号链接/Junction 逃逸）
    │   ├── devices.rs   # devices.json、120s 配对码、5 次失败锁定 60s 冷却与即时撤销
    │   ├── hooks.rs     # 默认零侵入；显式 hooks install/remove/status（备份+自有组）与 hook-callback 脱敏投递
    │   ├── tailer.rs    # 原生日志定位（含无 Hook 严格证据规则）与 12 MiB 尾窗整行增量推送（RESET 带 native_parent）
    │   └── helpers.rs   # git_branch / mention_paths / upload_attachment（会话结束删除）/ history / model_catalog / image（原 aux.rs 为 Windows 保留名）
    ├── client.rs        # yamux 客户端连接池、退避重连、断线即发 C(0)
    └── panel.rs         # GPUI 面板（配对/主机列表/桌面托管 Host 启停/二维码）
```

### 7.3 无头 Agent 本地管理通道（`admin` IPC）

`clim-remote --agent serve` 启动后在 `<data-dir>` 建立当前用户独占的本地管理 IPC（单行 JSON-RPC）：
- **Unix**：`<data-dir>/admin.sock`（文件权限 `0600`，目录 `0700`）。
- **Windows**：`\\.\pipe\clim-remote-admin-<sha256(canonical_data_dir)[..16]>`（仅当前用户 SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`）。
- **在线 vs 离线行为**：
  - `serve` 运行中时，`pair`、`projects`、`devices`、`sessions` 均通过该 IPC 操作内存状态并原子落盘，确保 `devices revoke` 在 `< 1s` 内立即踢断活跃连接、`pair` 在内存中即时生效；
  - `serve` 未运行时，`projects add/list/remove` 与 `devices list/revoke` 可离线操作本地 JSON 文件；`pair` 与 `sessions` 直接报非零退出码（`"Agent 未运行 / Agent not running"`）。

### 7.4 A 机 Hook 落地机制（对齐 `src/subagents/hooks.rs`）

- **默认零侵入**：Agent 拉起受管 CLI 时**绝不**自动改写 `~/.claude` / `~/.codex` 全局配置；无 Hook 时 `tailer.rs` 依赖 A 机本地严格证据定位（Claude 进程登记 / Codex 提问匹配 / Antigravity `history.jsonl` 比对），开箱即用。
- **显式可选 Hook 注册**：提供 `clim-remote --agent hooks install|remove|status <claude|codex|agy> [--yes]`；默认仅预览变更，带 `--yes` 时先备份原文件并仅合并/移除自有 Hook 组（对齐 `src/subagents/hooks.rs`）。
- **回调路径**：注册命令为 `'<clim-remote-exe>' --agent hook-callback <tool>`；Agent 拉起受管 PTY 时注入 `CLIM_REMOTE_HOOK_CHANNEL=<session_token>` 与 `CLIM_REMOTE_ADMIN=<admin_ipc>`；`hook-callback` 读取 stdin 并脱敏后，经本地管理 IPC 投递至对应会话收件箱。

---

## 8. 关键工程坑点（施工必防）

1. **Windows Named Pipe DACL 与防远程接入**：必须显式构造当前用户 SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`，结合 256-bit 令牌并在接受首条连接后立即关闭监听句柄。
2. **Hook 与日志流到达乱序导致的 `conflicted()` 误报**：必须把 `native_parent` 原子打包进 `RESET` 帧头，严禁依赖另一条 Stream 0 事件先到。
3. **统计卡片漏改 `estimate_pane()` / `agent_can_link()`**：源码当前硬要求 `pane.source.file` 非空并查本地 `prefs.project`/`agent_root`；不引入 `PaneBacking::Remote` 会导致统计卡片永远空白。
4. **`CompositionLog::ensure_local_hints` 误扫 B 机磁盘**：远程模式必须跳过本地固定线索探测，走纯内存 `read_remote`。
5. **`RemoteLogBuffer` 滑窗裁剪与游标失效**：每次头部裁剪按完整 `\n` 边界推进 `base_offset`；消费端游标 `< base_offset` 或 `generation` 不一致时必须触发 `Reset` 并置 `truncated/limited = true`。
6. **跨 OS 路径分隔符混用**：远端路径始终保持远端 OS 原生 `String`，严禁喂给 B 机 `PathBuf::join` 或 `local_fs.rs`。
7. **插件热更 / 崩溃残留句柄**：`Process::has_terminals()` 必须包含 `Bridge` 终端数；`exited()` / `stop()` 必须同步销毁 `Bridge`、唤醒挂起 RPC 并释放 `RemoteLogBuffer`。
