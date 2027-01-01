# 局域网远程开发插件与宿主通用远程扩展协议（阶段 1 + 对话模式与实时统计）

> 状态：可执行需求与刚性验收规范（2026-12-29，架构师细化版，可直接交付实施方按条编码与验收）。本文档描述目标需求、行为细则与验收标准，**不代表任何代码已实现**；一切完成度以源码与可复现验证为准。
>
> 配套文档：[技术设计 design.md](design.md) · [施工手册 implement.md](implement.md)

---

## 1. 背景、定位与术语表

### 1.1 目标

让机器 B 上的 `clim-gpui` 通过局域网远程使用机器 A 的开发环境（类似 VS Code Remote）：在 B 机原生 GPUI 工作台直接浏览 A 机授权项目树、创建并分屏可断线重连的保活远程终端，并同步使用**对话模式**与**实时统计**。

### 1.2 与现有插件的边界

- **[Tap Code 插件](../../../docs/Tap-Code跨端终端计划.md)**：面向「桌面 ↔ 手机」，依赖外部 Tap Code Core 进行跨端历史接力与手机配对；不承担桌面工作台远程项目树、分屏终端或对话模式投影。
- **本方案（`clim-remote` + 宿主通用远程协议）**：面向「`clim-gpui` ↔ `clim-gpui` / 无头 Agent」的桌面远程开发工作台，直接复用 B 机现有终端网格、嵌套分屏、Workspan、[对话模式](../../../docs/对话模式.md)和右侧实时统计卡片。宿主新增能力全部保持**插件中立**，严禁写死任何插件 ID。

### 1.3 术语表（严禁混用）

| 术语 | 定义 |
| --- | --- |
| **Machine A / Agent** | 被控端。既可由桌面 `clim-gpui` 通过 `runtime.component.v2` 托管拉起，也可在无 GUI 服务器上通过同一原生二进制 `--agent serve` 独立运行。 |
| **Machine B / Client** | 控制端。运行 `clim-gpui` 宿主与 `clim-remote` 客户端原生插件。 |
| **Host** | B 机 `clim-gpui` 桌面主程序，拥有 GPUI 窗口、终端网格、对话 UI 与实时统计卡片。 |
| **`host_id`** | 稳定、不透明的远程主机标识符（`1..=64` 位 ASCII `[a-zA-Z0-9._-]`）。 |
| **`remote_project_id`** | A 机白名单项目的稳定标识符，与 `display_path` 分离；B 机禁止将远端路径交给本地文件系统 API。 |
| **`session_id`** | A 机 Agent 维护的持久 PTY 会话 ID（断线重连与多端挂载的唯一键）。 |
| **`native_parent`** | CLI 自身产生的原生会话 ID（如 Claude/Codex/Antigravity UUID）。**严禁**与 `session_id` 混用或互替。 |

---

## 2. 已确认的核心决策（2026-12-29）

1. **支持无头被控端**：Linux（`x86_64` / `aarch64`）、macOS（`arm64` / `x64`）、Windows（`x64`）均可通过同一原生插件二进制加 `--agent` 独立运行，不依赖 GPUI、窗口系统或桌面主程序。
2. **首期范围定位为阶段 1**：聚焦「局域网安全传输与配对 + 远端项目树 + 可断线重连保活的远程终端」。完整远程文件树/编辑器与远程 Git 工作区明确划入后续阶段。
3. **宿主新增通用扩展协议**：在 `clim-gpui` 宿主侧新增插件中立的通用能力协议，不迁就现有 v1 单请求 `64 KiB` JSON-RPC 限制做残缺方案。
4. **「对话模式 + 实时统计」为首期刚需**：与远程终端同步落地，支持 Claude Code / Codex / Antigravity CLI 在远程终端中直接使用对话视图与实时统计面板。

---

## 3. 范围边界

### 包含（首期必做）

- 宿主通用扩展协议：`remote.bridge.v1`、`remote.workspace.v1`、`terminal.provider.v2`、`remote.telemetry.v1`。
- `clim-remote` 原生插件（Client + 桌面托管 Host）与同源无头 Agent CLI（`serve` / `pair` / `projects` / `devices` / `sessions`）。
- 可选 mDNS / UDP 发现 + 手动 `IP:Port` 兜底；单端口 `TCP + TLS 1.3 (mTLS) + yamux`；120s 一次性配对码/二维码 + Ed25519 公钥钉扎 + 设备撤销。
- 远端主机/项目树投影、持久 PTY 保活、`512 KiB` 环形输出缓冲续传、断网即 `Control(false)` 冻结清队、多端单写多读与显式接管。
- 远程对话模式（Claude Code / Codex / Antigravity CLI）与右侧实时统计卡片全量对齐本机体验。

### 不包含（划入阶段 2 / 3，严禁夹带）

- 完整远程文件树浏览、中央文件编辑器、文件写入/重命名/拖放/批量操作与文档内查找替换。
- 远程 Git 变更树、中央 Diff 工作区、暂存/取消暂存/提交/历史日志面板（首期仅透传当前分支名）。
- 公网穿透、STUN/TURN 或中继服务器（首期仅支持局域网直连及 Tailscale / ZeroTier 等直达 IP）。
- 端口转发面板。
- 跨机同步供应商 API Key、DPAPI 密文、钥匙串秘密或代理认证。
- 全局历史搜索（`Ctrl+K`）聚合远端历史。
- 远端多子代理完整转录阅读窗格（首期仅保留主会话对话模式与实时统计）。

---

## 4. 细化功能需求（FR-01 ~ FR-08）

### FR-01 宿主通用能力声明与兼容降级

1. 在 `src/plugins/capabilities.rs` 新增 4 个插件中立能力：`remote.bridge.v1`、`remote.workspace.v1`、`terminal.provider.v2`、`remote.telemetry.v1`，并强制校验依赖链（见 `design.md` 第 4 节）。
2. 插件安装预览与兼容性校验必须精确核对必需能力；缺少必需能力时拒绝安装/启动并给出明确双语提示。
3. 未声明上述新能力的既有 v1 插件（含 `terminal.provider.v1` 插件）**不得**收到任何新环境变量、新通道、新帧标签或新 RPC 方法。
4. 宿主不得在任何业务逻辑中硬编码 `clim-remote` 插件 ID；所有分发均基于能力协商结果。

### FR-02 本地双工并发通道与生命周期隔离

1. 声明 `remote.bridge.v1` 的原生插件在启动时获得独立的受权限保护本地双工 IPC（Windows Named Pipe / Unix Domain Socket），与主 JSON-RPC（`64 KiB` 单请求串行）完全解耦。
2. 通道强制单连接、当前用户独占权限（Windows DACL + `PIPE_REJECT_REMOTE_CLIENTS`；Unix 目录 `0700` / Socket `0600`）与一次性 256-bit `HELLO` 令牌鉴权；`5s` 内未完成鉴权立即回收。
3. 帧载荷上限 `1 MiB`，支持并发 RPC、主动事件推送、流式字节传输与每流信用窗口流控；大流传输期间主 JSON-RPC `ping` 不得被阻塞超时。
4. 插件意外退出、停用、卸载或触发无响应回收时，宿主必须立即关闭该通道、以明确错误失败所有挂起 RPC、将关联远程终端置为断开状态并释放全部 `RemoteLogBuffer` 内存，不得崩溃宿主 UI 或影响其他插件与本地终端。
5. `Process::has_terminals()` 必须同时统计 v1 子进程终端与 v2 桥接终端，避免后台健康探测在有活跃远程终端时误杀或扰动插件；`Process::stop()` 必须同步关闭桥接并等待终端句柄释放。

### FR-03 无头 Agent CLI 与桌面托管双形态

1. 同一原生二进制带 `--agent` 参数即进入无头模式，不初始化任何 GUI/GPUI 或窗口资源；目标平台：Linux（`x86_64` / `aarch64`）、macOS（`arm64` / `x64`）、Windows（`x64`）。
2. CLI 子命令与退出语义：
   - `serve --bind <ip:port> [--data-dir <dir>] [--mdns]`：**必须显式指定 `--bind`**；缺省直接以非零退出码报错并退出。显式指定 `0.0.0.0:<port>` 时必须在 stderr 打印全网卡监听安全警示后方启动。同时建立当前用户独占的本地管理 IPC（Unix `<data-dir>/admin.sock` `0600`；Windows `\\.\pipe\clim-remote-admin-<sha256(canonical_data_dir)[..16]>` SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`）。
   - `pair [--ttl 120] [--data-dir <dir>]`：经本地管理 IPC 向运行中的 Agent 申请生成一次性配对会话，输出 8 位配对码、地址、公钥 SHA-256 指纹前缀、过期时间戳与 URI 格式二维码（`clim-remote://pair/v1?addr=<ip:port>&fp=<64-hex-sha256>&code=<8-digit>`）；Agent 未运行时报非零退出码。
   - `projects add <dir> [--name <name>]` / `list` / `remove <id>`：管理白名单共享项目（在线走管理 IPC，离线改本地 JSON）；`add` 必须校验目录存在且非符号链接逃逸，拒绝非目录或未显式确认的根目录 `/`（及盘符根 `C:\`）。
   - `devices list` / `revoke <device_id>`：列出已授权设备（ID、名称、指纹前缀、最近活跃时间；在线走管理 IPC，离线改本地 JSON）；`revoke` 立即从持久列表移除并在运行中 `< 1s` 内踢断活跃连接，非存在 ID 返回非零退出码。
   - `sessions list` / `kill <session_id>`：经本地管理 IPC 列出/显式终止 Agent 托管的持久 PTY 会话；Agent 未运行时报非零退出码。
   - `hooks install|remove|status <claude|codex|agy> [--yes]`：显式可选的 Hook 管理命令；默认仅预览变更，传 `--yes` 时先备份原文件并仅合并/移除自有 Hook 组（详见下条）。
3. 数据目录隔离：默认 `~/.config/clim-remote/`（Unix）或 `%LOCALAPPDATA%\clim-remote\`（Windows），支持 `--data-dir` 覆盖；私钥文件权限收紧为 `0600`（Unix）或仅当前用户 SID 可读写 ACL（Windows）。
4. 桌面托管模式：A 机 `clim-gpui` 通过既有 `runtime.component.v2` 独立拉起同一 `--agent serve` 进程（脱离桌面 Job Object），退出 A 机桌面 UI 不杀掉远端持久 PTY；桌面面板额外提供 `workspace.selection.v1` 勾选共享项目、网卡选择与二维码展示。
5. Hook 隔离（默认零侵入）：启动受管 CLI 时**严禁自动改写用户全局 `~/.claude` / `~/.codex` 等配置文件**；无 Hook 时依赖 A 机严格证据定位。若用户主动通过 `hooks install --yes` 注册回调 `'<clim-remote-exe>' --agent hook-callback <tool>`，Agent 在拉起受管 PTY 时注入 `CLIM_REMOTE_HOOK_CHANNEL` 与 `CLIM_REMOTE_ADMIN`，由 `hook-callback` 读 stdin 脱敏后经本地管理 IPC 投递到对应会话收件箱。

### FR-04 局域网发现、配对与 mTLS 安全

1. 局域网发现（mDNS / UDP 广播）默认关闭或需用户显式开启；播报包仅允许包含 `device_name`、公钥 SHA-256 前 8 位十六进制与端口，**严禁**包含项目路径、用户名、会话列表或配对码。
2. 始终支持手动输入 `IP:Port`（兼容跨 VLAN、Tailscale、ZeroTier 等直达网络）。
3. 传输全程强制 **TCP + TLS 1.3 (mTLS)**，使用持久化 Ed25519 密钥生成自签名 X.509 证书并直接精确比对 32 字节公钥指纹，**禁止提供任何明文回退选项**。
4. 配对流程必须绑定当前 TLS 1.3 会话 `tls-exporter` 密钥材料（防 MITM 与重放），配对码默认 `120s` 过期且单次使用即销毁；连续失败 `5` 次立即作废本次配对会话并进入 `60s` 冷却（返回 `PAIR_LOCKED`）。
5. 撤销设备后 **1 秒内**必须断开该设备全部活跃 mTLS 连接与终端流，且旧证书无法自动重连（B 机状态置为 `auth_revoked`）。
6. **密钥不跨机**：A 机供应商 API Key、DPAPI/钥匙串密文、代理密码及全局 CLI 配置绝不传给 B 机；B 机只传递启动意图（`remote_project_id` + `tool` + 可选 `resume_native_id`）。
7. **日志卫生**：Agent 与插件日志严禁输出配对码、私钥、令牌、键盘输入正文、对话正文或附件内容。

### FR-05 远端主机与项目树 UI 交互

1. 远端主机与项目元数据独立存于宿主运行态 `RemoteRegistry`，**不写入 `workspace.json`（保持 v11 兼容）**；主机配对记录与书签保存在插件私有存储目录。
2. 侧栏项目树新增独立可折叠的「远程主机」区域，清晰区分 5 种主机状态：`offline`（离线）、`connecting`（连接/重连中）、`online`（在线）、`auth_revoked`（已撤权）、`incompatible`（协议不兼容），并支持悬停查看短错误原因与指纹前缀。
3. 远端项目节点展示项目名、远端 OS 图标、活跃会话数徽标；右键菜单列出 A 机实际探测到的 `available_tools`（Shell 与 CLI）及现有会话挂接入口。
4. **严格隔离本地操作**：选中远端项目时，禁用/屏蔽本地文件树、本地编辑器、本地 Git 扫描、外部 CMD/Explorer 打开、本地供应商绑定、本地 Hook 安装、本地历史续聊与命令模板直发，并提供明确的中英文不可用提示；**任何情况下不得把 `display_path` 传入 `src/local_fs.rs` 或 `std::fs`**。
5. 所有新增 UI 文案必须同时提供简体中文与英文，在常规宽度与窄窗侧栏（最小 `168px`）下不溢出、不遮挡关键状态与操作按钮。

### FR-06 远程终端保活、分屏与控制权

1. `terminal.provider.v2` 单插件默认并发终端上限提升至 `24`，仍受宿主窗口总上限 `32` 标签约束；超限时给出明确提示，不静默丢弃。
2. 远程终端标签支持与本地终端混排拖拽分屏、嵌套分屏与拖入 Workspan；首期远程终端**不写入**本地 `open-tabs.dpapi` / `open-tabs.sealed` 重启恢复快照。
3. **断线保护**：检测到网络中断、桥接断开或远端通知 `reconnecting` 时，宿主必须立即切至只读态（`Control(false)`），丢弃待发送输入队列（保留 `Resize`），界面清晰显示重连状态；重连成功后**严禁重放**断线期间盲打的按键。
4. **环形缓冲续传**：A 机每个持久 PTY 维护 `512 KiB` 有界环形输出缓冲与单调字节偏移 `seq`。重连时 B 机携带 `last_acked_seq`：
   - 位点仍在缓冲内：无损增量补发，`truncated = false`；
   - 位点已滑出缓冲：补发当前全量缓冲，`truncated = true`，B 机顶部显示非阻断截断提示。
5. **消费确认（ACK）**：宿主仅在 `alacritty_terminal::Processor::advance` 实际消费字节后合并上报 `acked_seq`（阈值 `≥ 16 KiB` 或距上次 `≥ 50 ms`），严禁对刚入队未解析的数据提前确认。
6. **断开与终止严格分离**：关闭远程标签默认只发 `D`（断开并保留 A 机 PTY 进程与 Shell 状态）；只有用户从菜单点击「结束远端会话」并二次确认后，才发 `T` 真正终止 A 机进程。只读端发出的 `T` 必须被宿主和 Agent 双重降级/拒绝为 `D`（或返回 `READ_ONLY`）。
7. **多端控制权**：同一 `session_id` 默认单写多读；后接入端默认为 `reader`（只读态）。点击「接管控制权」发 `K` 后，A 机先将原写端置为 `C(0)` 并切换写锁，再向新端发 `C(1)`。
8. **背压与突发输出**：大段连续输出（如编译日志）在无用户输入、子进程未退出情况下必须持续刷新到网格，且不饿死控制面 RPC。

### FR-07 远程对话模式（Claude Code / Codex / Antigravity CLI）

1. 在远程 `claude` / `codex` / `agy` 终端中，按用户全局「对话模式」偏好默认展示对话视图；支持在「对话 / 终端」之间切换（右上角按钮、右键菜单与命令面板）。
2. **纯内存增量日志流**：A 机定位原生 JSONL 日志（优先采用 Hook 提供的 `native_parent`；Antigravity 优先 `transcript_full.jsonl`；无 Hook 时在 A 机本地按严格证据规则定位，有歧义宁可不关联也不错配）。首次推送最近 `12 MiB` 尾窗内的完整整行，后续仅推新写完的 `\n` 结尾行；单批 `≤ 512 KiB`，单超长行 `> 32 MiB` 在 A 机跳过并标记 `TRUNCATED`。B 机在内存 `RemoteLogBuffer`（上限 `12 MiB`）中维护滑窗，**严禁落盘到 B 机磁盘**。
3. **会话切换与防冲突**：`RESET` 帧原子携带 `native_parent`（用于 `/clear`、`/resume`、文件替换或截断切换），B 机收到后重置 `RemoteLogBuffer` 与解析器状态并重新校验会话归属，避免旧会话与新会话混写或误报 `conflicted`。
4. **防误发到裸 Shell**：每次发送消息、排队发送或插队前，B 机必须核对最近上报的远端 `process_state`（`own` / `host`）；若已变为 `nothing` / `other`（如 CLI 已退出回到 PowerShell/Bash），拒绝发送并保留草稿在输入框中，提示用户切回终端。
5. **交互能力对齐本机**：
   - 支持排队与插队、轮次/步骤折叠、思考过程展示、成果卡与选择菜单卡片；
   - `@` 引用：通过 `telemetry.mention_paths` 按前缀懒加载远端相对路径（上限 `100,000` 条），遵守项目忽略规则，**不读取文件内容**；
   - 附件上传：粘贴/拖入的图片或文件通过 `telemetry.upload_attachment` 上传到 A 机**该会话专属临时目录**（单文件 `≤ 20 MiB`），回填远端 OS 原生路径供消息发送拼接；会话终止或清理时 A 机自动删除临时文件，绝不删除 B 机源文件；
   - 输入历史：上下键按需通过 `telemetry.read_cli_history` 只读读取远端 `history.jsonl` 尾部（`≤ 1 MiB`、最多 `200` 条）；
   - 模型与思考强度：按需通过 `telemetry.read_model_catalog` 只读读取远端非敏感模型目录（`≤ 512 KiB`，不含密钥/令牌）；
   - Antigravity 图片：仅在 JSONL 记录远端路径时，通过 `telemetry.fetch_transcript_image` 按需拉取（单图 `≤ 20 MiB`，B 机复用 `64 MiB` 总缓存上限）；文件缺失或超限时降级显示文件名与提示，不崩溃不重试风暴。

### FR-08 远程实时统计

1. 右侧「实时统计」卡片在远程标签下正常渲染：
   - 头部显示远端 CLI 标识与连接/在线指示灯；
   - 会话信息展示：主机名、项目名、远端展示路径（悬停完整路径）、远端分支名（`telemetry.git_branch`）、`sessionId`（取 `native_parent`，可一键复制）、运行时长、连接态、控制权状态（`writer` / `reader` + 「接管控制权」按钮）；
   - 统计指标与本机完全同口径：用户/助手/工具消息计数、Token 趋势曲线、模型与上下文占比（50% 黄 / 80% 红，未知上限不显示百分比）、上下文构成拆分（远程跳过本地固定线索探测并按既有逻辑标注推算部分）、工具调用三分组（内置 / MCP / Skill）。
2. 远程统计与对话模式共享同一个内存 `RemoteLogBuffer`，不得为统计另建重复的远程日志订阅流或调用本机 `subagents/discovery.rs::open`。
3. 隐藏本机专属但无远端语义的字段（或明确标注不可用），不得把空值伪造为 `0`。

---

## 5. 刚性验收标准（AC-01 ~ AC-36）

每条验收项必须给出明确证据（自动化测试名、命令输出、抓包记录或双机实测说明）；**未实测项一律标记「未验」，不得标记通过**。

### 组 A：宿主协议与兼容隔离

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-01` | 插件声明未登记或缺失依赖的新能力（如只写 `remote.telemetry.v1` 不写 `remote.bridge.v1`） | 安装/加载清单校验 | 校验明确拒绝，提示缺失依赖能力名 | `capabilities.rs` 单元测试 |
| `AC-02` | 旧版 `terminal.provider.v1` 插件与普通声明式/原生插件 | 启动、打开终端、执行命令、`ping`、停止 | 不创建 Pipe/UDS，不注入 `CLIM_REMOTE_BRIDGE`，不发送新帧标签，并发上限仍为 `8` | 回归测试 |
| `AC-03` | 模拟 `remote.bridge.v1` 插件持续双向传输 `1 MiB` 块 | 连续压测 `>= 10` 个 `1 MiB` 块期间每 `200 ms` 发主 JSON-RPC `ping` | 全部 `ping` 均正常返回 `"pong"`，单次往返 `< 50 ms`，无超时误杀 | 集成压测 |
| `AC-04` | 本地桥接端点鉴权负例 | 错误 `token` / 未发 `HELLO` / 超时 `5s` / 第 2 个并发连接 | 宿主全部拒绝，监听句柄在首条认证连接建立后已关闭 | `bridge.rs` 单元测试 |
| `AC-05` | 本地桥接帧校验与异常断开 | 发送 `reserved != 0`、`len > 1 MiB`、或强杀插件进程 | 宿主立即失败所有挂起 RPC、断开关联远程终端、释放 `RemoteLogBuffer`，UI 无崩溃且其他插件正常 | 单元测试 + 故障注入 |
| `AC-06` | 插件后台健康探测（`probe_due`） | 打开至少 1 个 `terminal.provider.v2` 终端并空闲 `> 15s` | `has_terminals()` 返回 `true`，不触发空闲探测抢占；`stop()` 同步释放所有桥接流 | `runtime.rs` 单元测试 |

### 组 B：无头 Agent 与传输安全红线

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-07` | Linux 无 GUI 环境与 Windows x64 | 运行 `clim-remote --agent serve --bind <ip:port>` | 独立启动成功，无任何窗口/X11/Wayland/GPUI 依赖 | 实机运行（双平台） |
| `AC-08` | 隐式监听防护 | 无 `--bind` 启动 `serve`；或显式 `--bind 0.0.0.0:<port>` | 无 `--bind` 非零退出拒绝启动；显式 `0.0.0.0` 输出安全警示 | CLI 集成测试 |
| `AC-09` | 配对码过期与防爆破 | 使用过期配对码；或连续 5 次输入错误配对码 | 过期返回 `PAIR_EXPIRED`；第 5 次错误立即销毁配对会话并进入 `60s` 冷却返回 `PAIR_LOCKED` | 单元测试 + 集成测试 |
| `AC-10` | 防 MITM 通道绑定与指纹钉扎 | 篡改服务端公钥指纹或重放另一 TLS 会话的 `proof` | 握手或配对校验直接拒绝，业务流无法建立 | 加密安全负例测试 |
| `AC-11` | 设备即时撤销 | B 机保持活跃终端输出时，A 机执行 `devices revoke <id>` | `1s` 内切断 mTLS 与终端流；B 机置 `auth_revoked`；使用旧证书重试连接被拒绝 | 双端集成测试 |
| `AC-12` | 白名单与路径逃逸防护 | 对 `projects add`、`mention_paths`、`upload_attachment`、`fetch_transcript_image` 传入 `..`、绝对路径或逃逸符号链接/Junction | 全部被拒绝并返回 `PATH_FORBIDDEN`，不泄露文件存在性或内容 | 跨平台负例单测 |
| `AC-13` | 传输加密检查 | 在局域网/回环抓包完成配对、敲键、大输出与日志流传输 | 抓包仅见 TLS 1.3 密文记录，无明文命令、路径或对话内容 | 抓包核验 |
| `AC-14` | 密钥与日志卫生检查 | A 机配置合成供应商 API Key 与代理密码后走完整远程对话流程 | B 机内存/落盘/日志及插件、Agent 日志均无 API Key、代理密码、配对码、私钥、按键正文或对话正文 | 关键字扫描 + 审计 |

### 组 C：远程项目树与可重连终端

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-15` | 远端项目树挂载与配置隔离 | B 机配对 A 机（含 2 个授权项目，其中 1 个与 B 机本地项目同名） | 侧栏独立折叠区显示 2 个远端项目及在线态；`workspace.json` 不含远端项目且版本仍为 v11；同名本地项目互不串扰 | 单测 + 实窗核对 |
| `AC-16` | 本地操作隔离 | 选中远端项目尝试打开 Files / Git / 外部 CMD / 供应商绑定 / Hook 安装 | 全部被拦截或隐藏，绝不调用 `local_fs.rs` / `git/reader.rs` | 代码审计 + 单测 |
| `AC-17` | 并发配额与混合分屏 | 打开 `> 8` 个（如 `10` 个）远程终端并与本地终端拖放分屏、放入 Workspan；尝试超 `24` 或总 `32` | `10` 个远程终端正常运行与分屏；超限给出明确提示且不破坏现有标签 | 集成测试 + 实窗 |
| `AC-18` | 断网冻结与禁重放 | 远程 Shell 正在运行时阻断网络；期间盲打 `echo DANGER` + 回车；随后恢复网络 | 断网瞬间切为 `Control(false)` 并清空待发队列；恢复后 Shell **未执行** `echo DANGER` | 双机/代理断流实测 |
| `AC-19` | `512 KiB` 环形缓冲续传与截断 | Case 1：断网期间产生 `100 KiB` 输出后重连；Case 2：产生 `1 MiB` 输出后重连 | Case 1 无损补发且无重复/丢字、`truncated=false`；Case 2 补发最新 `512 KiB` 且 UI 显示截断提示 | 单元测试 + 实测 |
| `AC-20` | 断开保活 vs 确认终止 | 远程 Shell 启动长驻进程并记下 PID；关闭 B 机标签后重新挂载；再显式点「结束远端会话」确认 | 关闭标签后 A 机 PID 存活且输出状态保留；确认终止后 A 机进程退出并从 `sessions list` 移除 | 双机实测 |
| `AC-21` | 多端单写多读与抢占 | B1、B2 同时挂载同一 `session_id`；B2 初始尝试输入与发 `T`；再由 B2 点「接管控制权」 | B2 初始为只读，输入被丢弃、`T` 不杀进程；接管后 B1 收到 `C(0)` 冻结、B2 收到 `C(1)` 可写 | 集成测试 + 双端实测 |
| `AC-22` | 无输入大段突发输出与 ACK 语义 | 远程执行连续输出 `> 2 MiB` 且不退出的脚本，不敲任何键 | 终端持续刷新不卡死；`acked_seq` 仅在 `Processor::advance` 消费后递增上报 | 集成回归测试 |

### 组 D：远程对话模式

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-23` | 远程启动三大 CLI | 在远程项目分别启动 Claude Code、Codex、Antigravity CLI（开启全局对话模式） | 默认进入对话视图，流式显示回复、步骤折叠、思考过程与选择菜单；可随时切换回终端视图 | 双机实测（逐 CLI 标注） |
| `AC-24` | 无 Hook 定位与有 Hook 切换 | Case 1：未安装 Hook 发起首句提问；Case 2：已接专属 Hook 下执行 `/clear` 与 `/resume` | Case 1 在 A 机严格证据定位后关联显示；Case 2 收到带新 `native_parent` 的 `RESET` 帧后清空并切换新会话，无 `conflicted` 误报 | 集成测试 + 实测 |
| `AC-25` | 裸 Shell 误发拦截 | 在远程对话模式中退出 CLI 回到 PowerShell/Bash，然后点发送或回车 | `process_state` 拦截发送，草稿完整保留在输入框，终端未收到该消息 | 单测 + 双机实测 |
| `AC-26` | 排队、插队与输入历史 | CLI 工作中输入排队/插队消息；按上下键翻看历史 | 行为与本机对话模式一致；`read_cli_history` ≤ `1 MiB` / `200` 条 | 实测 |
| `AC-27` | `@` 路径引用 | 对话输入框键入 `@` 及目录前缀 | 弹出远端相对路径（遵守忽略规则、不读文件内容、支持按前缀懒加载），不扫描 B 机磁盘 | 单测 + 实测 |
| `AC-28` | 临时附件上传与清理 | 粘贴 1 张 PNG 图片（`< 20 MiB`）与 1 个超限文件（`> 20 MiB`） | 合法图片上传到 A 机会话专属临时目录并成功作为附件发送；超限被明确拒绝；会话终止后 A 机临时文件已删除，B 机源文件未动 | 集成测试 + 实测 |
| `AC-29` | Antigravity 图片按需拉取与降级 | 记录引用有效图片、已删除图片、超 `20 MiB` 图片 | 有效图片显示缩略图与大图且总缓存 `<= 64 MiB`；缺失/超限降级显示文件名与提示，不崩溃不重试风暴 | 单测 + 实测 |

### 组 E：远程实时统计与 UI

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-30` | 本机与远程解析口径一致性 | 使用同一份合成 Claude / Codex / Antigravity JSONL 分别喂给本机 `File` 与内存 `RemoteLogBuffer` | `Feed`、`CompositionLog` 与 `LinkedSample` 产出的消息数、Token 汇总、上下文占比与工具分组完全一致 | 自动化对比单测 |
| `AC-31` | `RemoteLogBuffer` 滑窗裁剪 | 向缓冲连续推入 `> 16 MiB` 完整行，触发多次头部整行淘汰 | 缓冲内存常驻 `<= 12 MiB`；游标过期时明确重建并置 `limited=true`，无错位、无 panic、不写 B 机磁盘 | 单元测试 |
| `AC-32` | 统计卡片远程信息与接管 | 查看远程终端右侧实时统计卡片（`writer` 与 `reader` 两种态） | 准确显示主机、远端展示路径、分支名、`sessionId`（可复制）、状态灯、控制权；`reader` 态可一键「接管控制权」 | 实窗截图/核对 |
| `AC-33` | 双语与窄窗布局 | 切换简中/英文、浅/深主题、收窄侧栏至最小宽度 `168px` | 全部新增文案已双语化，无乱码、无截断遮挡关键按钮或状态灯 | 实窗核对 |

### 组 F：回归、边界与发布门禁

| 编号 | 场景 / 前置条件 | 操作 / 输入 | 必须满足的预期结果 | 验证手段 |
| --- | --- | --- | --- | --- |
| `AC-34` | 仓库构建与测试门禁 | 执行 `implement.md` 所列全部 `fmt` / `check` / `test` / `clippy` 命令 | 新增/改动模块全部通过；若并行既有文件报错必须单列原因，严禁擅改无关文件 | 命令输出 |
| `AC-35` | 跨平台实机矩阵 | 记录实机测试组合（至少：Windows B ↔ Windows A 桌面托管、Windows B ↔ Linux A 无头） | 逐项记录平台、OS、CLI 版本与结果；未实测项（如 macOS）在 `verification.md` 显式标「未验」 | 验收报告 |
| `AC-36` | 工作区卫生与回滚说明 | 检查 `git status` 与既有修改 | 既有无关修改（`CHANGELOG.md`、`src/settings/appearance.rs`、`src/settings/general.rs`）未被覆盖或夹带；交付说明包含禁用/回退方式 | `git diff` 核对 |
