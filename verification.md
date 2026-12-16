# 上次会话与后台任务 · 2026-12-16 · TEMP 仅开发版

- 参照 CLI-Manager 的 `App.tsx`、`restoreSessions` 与 `BackgroundTasksPanel.tsx`。原 FarDock 有默认开启的 Hook 活动列表，但没有保留进程的标签状态或退出快照。新版区分同一进程内接回终端、完全退出后重新启动以及复核后原生续聊。
- Windows 扩展屏、独立工作区和 CLI Home，临时 GPUI 测试入口连续启动 9 个非聚焦测试进程，通过菜单键盘选择和窗口控制器驱动真实 CMD / ConPTY。验证转入后台后仍有输出、取消丢弃并恢复同一会话 UUID、结束记录清除、确认终止、最小化保活、从项目找回而不重复启动。
- 两个标签正常退出，下一次启动询问前未创建终端。确认后标题、同项目左右分屏恢复，未重放命令；关一个再退出只询问一个，拒绝后再启无提示。验证自动恢复、跨项目上下分屏与焦点、关闭恢复后不再提示。用同名目录阻断快照写入，确认取消退出且两个进程仍活动，解除阻断后重试成功。
- 临时入口已移除。正式回归包含旧设置默认值、快照加密/损坏/过大/重复标识、配置变化与 SSH 目标缺失、合成 Codex 和 Claude JSONL 原生参数及身份校验。离线 fmt、check、Clippy、开发版构建通过，常规 385 项通过，另 2 项隔离 Codex 测试单独通过。
- 未测试真实远端 SSH、在线续聊和各 Shell 窗口，不承诺跨进程保活、崩溃恢复、Shell 画面回放或 SSH Agent 安装任务。未操作用户已安装程序、未打包。

# Windows 安装包同目录安装 · 2026-12-16

- 旧脚本只允许首次安装目录包含 data。复现：只放安装包，从目录内外启动均退出 2，空目录成功。修正后仅首次安装检查允许当前安装程序或名称与版本资源匹配的常规安装包文件，卸载时不放宽 data 内容检查。NSIS 宏未命中代码图，以脚本、差异和实际安装结果为准。
- 在专用注册表键、临时快捷方式及隔离目录运行 NSIS 静默测试，使用相同 Release 负载和 zlib 测试压缩。首次测试因 NSIS 不识别被引号包裹的 /D 参数落入默认目录，已核对并获授权清理；后续加目录边界校验并禁用默认选盘。中文含空格目录内运行、改名运行、外部启动且目标有旧安装包、新目录、升级、静默卸载后保留数据并重装均通过。无版本资源的同名文件、无关文件、未标记非空 data 被拒绝，原内容保留。
- 只重打 1.3.5 x64 安装包（NSIS LZMA），校验 CRC、中文提示、主程序与许可内容。SHA-256：`4852A6D3895228F8018AEEE261DA2D40210501331387E8FD90959611A0DEF4F3`。未执行正式注册表安装、交互式删除数据或更改用户目标目录。Rust 与 ZIP 未变。

# Windows 终端大段输出停读 · TEMP · 2026-12-16

- 旧代码：普通连续写入不一定触发。隔离 PowerShell，在首批 2,200 行积压后让 PTY 读，再通过文件通知子进程输出标记并保持运行。仅收到 1 次唤醒，3 秒后网格仍无标记；发送回车后标记出现。不是单纯少画一帧。alacritty_terminal 0.26.0 在持锁解析达到 65,535 字节时可以直接返回，Windows 管道未读到空就可能没注册后续唤醒。
- 修复：Windows 适配层按读字节累计，达到预算时追加一次 IOCP 可读事件，不向 CLI 注入输入、不定时刷新、不强制回底。复用已锁定的 polling 3.12.0（Apache-2.0 或 MIT）。回归用例改用编号逐行比对并检查下一批标记的唤醒，在子进程退出前完成；单独连续复测 5 次通过。
- 左侧扩展屏隔离 GPUI 窗，保持失焦、隐藏侧栏，CMD 启动 PowerShell。首次脚本因禁用当前目录程序查找未运行，改用显式相对路径后重测。7 帧实窗显示第 2,200 行和后续两批末尾；上翻 80 行后再输出，正文区域像素不变，回底看到更新，下一批继续跟随。已移除临时测试入口。
- Windows：fmt、workspace check、全目标 Clippy、382 项常规测试、2 项隔离本机 Codex 测试及开发版构建通过。未重放用户的 Codex 会话，未单独复现仅鼠标点击就恢复的现象，未测 WSL、SSH。未打包。

# 侧栏 Hook 呼吸灯 · TEMP · 2026-12-16

- 对照原版 `SidebarFooter.tsx` 与 `tab-runtime-breathe`，修正静态圆点错误绑定本地通知开关的问题。GPUI 在灯可见时按 1.8 秒循环，直径 9 px，透明度 100% → 55% → 100%，圆环扩散 0 → 4 → 0 px。动画不读文件；启用系统减少动态效果时遵循 GPUI 的动画策略。
- 左侧扩展屏测试窗口，隔离 HOME 与模拟 Codex 配置。分别提供空配置、仅子代理组、子代理和任务两组，实际检查结果依次为 0/2、1/2、2/2。采集灰、黄、绿共 42 帧，三色中心像素亮度均发生变化；点击灯进入 Hook 设置。[绿灯实窗放大录屏](docs/hook-light-dev.gif)。只检查本机配置，不判定 CLI 已信任，不自动重装。未修改真实 CLI 配置。
- 首次实窗发现按钮重复设置 hover 会触发 GPUI 断言，改成每个按钮只注册一次；复测通过并移除临时入口。

# 历史会话第二轮与本地数据 · TEMP · 2026-12-16

- **Windows 开发版**：fmt 检查、workspace check、Clippy 全目标、379 个常规测试通过；忽略的 2 个本机测试串行通过。已构建 `target/debug/fardock.exe`。未关闭用户运行的旧预览版，未打包、安装或卸载。
- **实窗**：左侧扩展屏 1344×872 独立 GPUI 测试窗口，仅向测试 PID 派发事件并截图。[命名页](docs/history-naming-dev.png)、[来源卡片](docs/history-sources-dev.png)、[12 项来源选择](docs/history-workspace-dev.png)、[恢复确认](docs/history-recovery-dev.png)。在隔离的 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR 中创建 108 条合成记录；第一次确认删除后主列表 100 → 99。第二次运行同一隔离目录，关闭再打开时直接显示 103 行（含日期标题），未启动索引请求。取消再确认删除另一条，核对原路径消失，点击检查、执行、确认后同一路径恢复。测试入口已撤除。
- **数据层**：覆盖重启后复用加密元数据、不改写相同缓存、损坏重建、文件变化、来源切换和搜索；Codex 祖孙顺序、拒绝错误父链、独占失败、硬链接、拒绝覆盖、清理保护与清单导出。验证安装旁 data 路径和环境覆盖、标准来源同步 Hook 但不修改启动 Home。新加 10 种来源使用合成格式测试，OpenCode 用 Windows 系统 SQLite。智能标题测试使用本机回环、假密钥，覆盖 Claude Messages 和 Codex Responses。
- **边界**：原版历史单删、批删均有确认，不做无提示移除。缓存未引入常驻文件监听；来源存在旁置文件或 WAL 时会重新读取。NSIS 正式 / DEV 均通过预处理，脚本以测试输入解析到末尾后主动停止，未生成安装文件。未实测安装升级、真实账号、所有 CLI 版本、真实工作区迁移或中文 IME。旧版路径不会自动导入；切换或清理构建目录前先备份 data。参见[数据与回退](README.md#本地数据与卸载)。

# 历史来源与会话工作台 · TEMP · 2026-12-16

- **自动化**：移除临时入口后 fmt、workspace check、全目标 Clippy 通过，常规测试 365 通过，另 2 项本机 Codex 用例串行通过。首次并行包含忽略项时，多图粘贴用例在 Codex 0.178.0 显示两张图后将后两条路径当成文本，未等到第四张；串行复测未复现，未改粘贴代码，仍有时序风险。
- **构建**：开发版链接成功，但旧开发进程占用 `target/debug/fardock.exe`，Cargo 最后替换文件时报 OS error 5，原进程和文件未动。将本次链接输出复制到 `target/debug/history-preview/fardock.exe`，二者 SHA-256 相同，未打包。退出旧实例后可重新执行 `cargo build --bin fardock` 更新常规路径。
- **入口**：Windows 左侧扩展屏，独立工作区、Codex / Claude Home 和 CMD。定向向无焦点 GPUI 测试窗口派发鼠标和按键，仅截取测试 PID。右击项目 → 会话历史进入[工作台](docs/history-workspace-dev.png)，项目及默认 CLI 正确；测试窗口关闭历史后原 CMD 仍在。查看设置、项目下拉、卡片右键、批选和取消。测试入口已撤除，未操作原版窗口、系统剪贴板或真实历史。
- **布局**：1344×872 深色；分栏由 276 拖至 326；898×612 浅色英文核对单栏详情。首次布局视口为零时直接 reveal 会把父项滚出窗口；GPUI 0.3 在首次布局和改宽时还会清空离屏高度提示。修复后再开父项仍可见，点击列表滚动轨道从第 0 行移到第 71 行，再回第 0 行。
- **合成记录**：100 个主会话、8 个子会话。展开后列表增加 8 行。Ctrl+Shift+F 全局搜正文，Enter 选中，Ctrl+F 和 Enter 定位第二次命中，[跨页高亮](docs/history-search-dev.png)位于 1281–1440 / 1906。核对排序、别名和标签、收藏、重开读取、切换用量及八个详情视图。另用大于 4 MiB 的 JSONL 验证首尾搜索、偏移缓存耗尽回退、替换文件及取消。
- **[来源与还原](docs/history-sources-dev.png)**：在同一隔离窗口另选一份合成记录，确认移除后主列表 100 → 99，原路径消失。选择备份、检查、确认还原后原路径恢复，来源中再次有 108 份 JSONL。测试覆盖关闭来源、文件占用、清单异常、同名冲突、部分成功。外部 CLI 不受进程管理，用户仍需自行关闭；批量非事务。
- **未覆盖**：真实账户和远端续聊、真实历史变更、其它 DPI 和中文 IME 组合输入。界面操作与状态切换混合验证，未逐一点击所有可见控件。支持范围和未等效项见[清单](docs/功能清单.md)。工作区新增字段有默认值，不迁移原 CLI 库；回退前先还原归档并备份工作区，旧版再次保存可能丢弃新偏好。

# 终端滚动、悬停与文件右键 · TEMP · 2026-12-16

- **Windows 实窗**：在左侧扩展屏，用隔离工作区和 CLI Home，向独立 GPUI 窗口派发鼠标、键盘事件。临时测试入口已移除。用户原来的开发进程保持运行；未操作真实项目或系统剪贴板。
- **[回滚](docs/terminal-scroll-dev.png)**：旧版只在绘制时画矩形，没有命中区。实测 CMD 输出 180 行，按住滑块偏移保持 70，移出轨道拖到 153，松手后仍为 153，点击 ↓ 归零，点击轨道到 129；全程未产生文字选区。两个 CMD 分屏点击右侧按钮，偏移从 [30, 140] 变为 [30, 0]。初次测试落点在滑块上方 2 px，实际触发轨道跳转；按实图校正后复测通过。备用屏和输出追加用终端网格测试，未覆盖所有 TUI。
- **[详情](docs/tab-hover-dev.png)**：悬停后移入卡片，超过离开延迟仍可见，打开菜单后消失。修复标签离开事件覆盖卡片进入事件导致提前关闭。验证 ID 缩略规则；未在真实 CLI 上核对复制结果或 SSH 卡片。
- **[文件](docs/file-menu-dev.png)**：实窗验证目录、忽略、路径格式二级菜单、空白根、Ctrl 多选、右击保留选择、两文件复制到空目录、剪切移动、Delete 确认后 Esc 取消、新建并核对磁盘。初测发现淡化与行背景重复注册 hover 导致 GPUI 报错，已合并样式并复测。单测覆盖项目隔离、忽略保存重载、AI 树、路径、冲突、链接与禁止永久删除。未实删或调用用户回收站，未实点资源管理器和 Git 差异。批量写入不是事务，失败后需核对刷新结果；不支持跨项目文件剪贴板及确认覆盖。
- **构建**：移除临时入口后，fmt --check、check、clippy --all-targets、test --workspace -- --include-ignored（346 项）、build --bin fardock 通过。仅更新开发程序，不打包。

# 标签关闭 · TEMP · 2026-12-16

- Windows 隔离扩展屏，三个 CMD 真实进程。默认点 × 直接关；在终端行为页点击开关，读回 v8 配置；复测 ×、中键、Ctrl+Shift+W、Esc、点外部、英文浅色下置标签确认、右键关闭其他标签、目录停止开关两态和退出取消。使用 GPUI 定向事件及动作处理器，不操作用户窗口。临时入口已移除。

# 终端工作区与图片粘贴 · TEMP · 2026-12-16

- **根因与回归**：旧入口只读 `ClipboardItem::text()`，截图无文字。现在文件、图片、文字按类型分发；解码和临时 PNG 编码复用 GPUI 已依赖的 image 0.25，未增加第二套图片库。ConPTY 实测 Codex 0.178.0 初始化早期会把粘贴当文本，连发多张还会合为一段；等待就绪后每张独立输入并间隔 180 ms。用 `cargo test codex_accepts_screen_capture_as_an_image_in_conpty -- --ignored` 验证至 `[Image #4]`，包括中文空格路径。此项要求已安装兼容的 Codex。
- **扩展屏实窗**：隔离 FarDock、Codex 和 Claude 目录，未操作系统剪贴板、原版或实际账号。通过 GPUI 粘贴处理器注入合成位图、单文件和双图片文件，实际 Codex 依次识别到第 1、2、4 个附件；不提交模型请求。双 CMD 核对切换时取消、目标正确、关闭后临时文件清除且源文件保留。深层隔离路径曾启动异常，短路径通过，未覆盖所有安装环境。
- **交互**：用临时 GPUI 测试入口向测试窗口派发鼠标和键盘事件，并调用实际动作处理器。[标题栏布局](docs/terminal-layout-dev.png)核对三标签、侧栏换边、标签下置、辅助面板隐藏、重启保留、恢复默认、英文浅色与 Esc。[跨项目分屏](docs/terminal-split-dev.png)核对右击非当前标签、改名、左右和上下分屏、交换、复制、批量取消和确认、拖排、拖分隔条至 61%。分屏绘制后输入不同标识，两边 ConPTY 分别只出现自己的文本一次。[眼睛预览](docs/terminal-preview-dev.png)使用手动关联的合成主会话，实看标题、列表、代码块和雨景。
- **测试边界**：同帧创建分屏并立即输入时曾看见 CMD 换行残影；分屏绘制后输入未重现，尚未排除极快操作的重绘问题。临时测试直接退出 GPUI 曾触发线程局部存储析构异常，改走应用的确认退出和窗口关闭回调后完整通过。临时测试入口已移除。不包含物理剪贴板全链路、所有 CLI 实机、WSL 自定义挂载、SSH 上传、嵌套多窗格、保存原生续聊到侧栏、完整 GFM 或联网天气。
- **检查**：Windows 下 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo clippy --workspace --all-targets`、`cargo test --workspace --quiet -- --include-ignored`（329 项）和 `cargo build --bin fardock` 通过。仅开发版，v8 缺失字段取默认，未打包。降级前退出应用，恢复[旧工作区副本](README.md#本地数据与卸载)。

# 原生供应商长文档 · TEMP · 2026-12-16

- **复现与对照**：原 `allowed_field` 会拒绝合法的 `[mcp_servers.chrome-mcp-server.tools.chrome_navigate]`，编辑器还限 32 KiB，`codex_args` 又要求整份配置能通过 Windows 命令行。对照[原版生成与 Home 隔离逻辑](.trellis/research/gpui-migration.md)，改成分层合并与独立 profile。
- **Windows 实窗**：仅扩展屏，临时 GPUI 测试入口调用实际设置页、供应商详情、编辑器和 Ctrl+S 处理器，不操作系统剪贴板。首次测试夹具协议误填 `openai_responses` 导致无可编辑项，改成原生 `responses` 后复测。无效 TOML 未覆盖原件；随后保存 38,595 字节含 500 个附加工具的合成文档，关闭详情再打开，回显及 workspace.json 与输入一致。另测从磁盘重新加载、CRLF、超过 512 KiB 拒绝且原内容不变、嵌套凭据拦截、通用配置合并与 Claude JSON 快照。
- **实际消费**：独立 Home、合成密钥、本机 Codex 0.178.0。经 `Session::spawn_project` 和 ConPTY 运行 `mcp get`，读回禁用的合成 MCP 命令与数组，未执行 MCP 服务；原 config.toml 字节不变，退出后临时 profile 已清理。另用临时回环测试入口执行 `codex exec --ephemeral`，本机 /v1/responses 收到预期模型、测试认证、自定义头与测试输入，CLI 返回 0。
- **检查**：`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace -- --include-ignored`（311 项，含需要本机 Codex 的测试）、`cargo clippy --workspace --all-targets` 和开发构建通过。未测试真实 MCP 授权弹窗、线上服务、Claude 实机、旧版 Codex 或强制结束后的清理。仍为 v8，回退请恢复[旧工作区副本](README.md#本地数据与卸载)。

# 供应商文档与表单 · TEMP · 2026-12-16

- **实窗**：Windows 扩展屏，独立 FARDOCK_HOME、CODEX_HOME 与 CLAUDE_CONFIG_DIR，合成供应商、非生产密钥。核对[表单](docs/provider-form-dev.png)和[完整配置](docs/provider-document-dev.png)。实测编辑 TOML 注释、无效输入定位与禁用保存、切换文件与关闭时继续编辑/放弃、保存 auth_mode、改通用开关、返回实时差异、退出重开及切换活动密钥，读取工作区核对。Claude 新建表单保存完整 /v1/messages 地址、认证选择及自动生成的 JSON。修复取消后实时差异一直加载的问题。
- **真实启动**：临时测试入口读取上述工作区，经 LaunchProvider、Session::spawn_project 和 ConPTY 启动本机 Codex 0.177.4。起初空白 Home 有初始化交互，改用预置独立项目和测试 Home。补图同结构的 TOML 在传入 disable_response_storage 时出现 unknown configuration field；保留原文、从生效层和启动参数剔除后，同一份配置可发出请求。最终回环服务两次 POST 均核对 /v1/responses、第二把测试密钥、模型、Header 和 reasoning.effort=high。仅证明请求到达，不证明线上生成效果；测试服务不提供完整模型元数据，TUI 有警告。
- **自动化**：旧测试中反向 Tab 仍期望进入已移出表单的公共配置，已改为检查备注、专属文档顺序。移除临时入口后 cargo fmt --all -- --check、离线锁定 workspace check / test（307 通过）、Clippy 全目标 -D warnings、debug build 通过。新增测试覆盖完整文档往返与密钥保护、单独替换非活动密钥、模型生成与手改、差异脱敏、Body 白名单、Claude 子进程设置，以及回环模型发现认证。
- **边界**：本机配置只读比对受管字段，不写 CLI Home、不加载本机 auth.json 的凭据。未实现代理接管、跨协议转换和任意 Body 注入。Claude 的实际模型推理、真实账号、WSL、高 DPI 与中文输入法候选窗没有端到端验证。工作区仍为 v8，新增可选字段；旧开发版重新保存可能丢弃这些选项。未打包。

# 托管 Codex 供应商与原生续聊 · TEMP · 2026-12-15

- **复现**：Windows，本机 Codex 0.177.4，独立临时 Home、合成 JSONL、占位密钥和回环服务。相同原生历史，用 app-server 显式指定不同的 `modelProvider` 恢复，重现 `custom` → `fardock` 的 `-32600`。只把表名替换还不够：实测同名表深合并会把旧的模型目录和 Header 带到新进程；只有环境密钥时，`requires_openai_auth=true` 仍让 TUI 停在登录页。
- **修复验证**：临时测试入口经历史扫描、启动前复核、供应商快照与真实 ConPTY 启动本机 Codex（含 npm `.cmd`）。用新版本跑 5 组：原版 `custom`、旧 `fardock`、`team_old` 配单表推断与自定义 `env_key`、显式多表选择与 `OPENAI_API_KEY`、新建单表。四次恢复均显示历史标记，回环 `/responses` 收到含标记的请求，原合成线程新增消息；新建未带历史。五组均校验了测试认证与自定义头，未命中旧端点。开启模型发现时只访问新端点的 `/models`。Codex 自己在临时配置追加了屏幕阅读器检测标记，未替换供应商配置。
- **界面**：扩展屏独立工作区，深色中文和浅色英文，通过设置 → 供应商 → 生效配置核对[表名、密钥变量、滚动和字段来源](docs/codex-provider-dev.png)。未操作用户工作区、原版应用或真实供应商。回环服务未提供模型元数据，CLI 有回退提示；旧 `disable_response_storage` 在该版本被忽略。线上模型可用性、费用、WSL 与在已运行进程里跨供应商 `/resume` 未验证。
- **构建**：移除临时测试入口后，`cargo fmt --all -- --check`、离线锁定的 workspace check、301 个测试、Clippy 全目标 `-D warnings` 和开发版构建通过。仍为工作区 v8，未打包。

# 状态栏与 Hook 二次核对 · TEMP · 2026-12-15

- Windows 扩展屏 1574×973，深色中文，独立 FARDOCK_HOME、CLAUDE_CONFIG_DIR、CODEX_HOME 和四个合成配置根目录。对照[状态栏](docs/workspace-statusline-dev.png)与[Hook](docs/workspace-hooks-dev.png)。未修改真实配置，未打包。
- 三种状态栏均在隔离目录经界面确认写入。Claude 的命令用合成输入输出 DemoModel / 22%；Codex TOML 读回四个原生字段。Antigravity 保存叠加方案、重开、目录移到首位，确认 stack_with_default 为真，按写入参数调用 EXE，输出目录、模型、状态、22% 和输入 83，缺失输出项未伪造。
- Kimi 从关闭到启用，实测安装、移除、重装。初版移除最后一组后空 TOML 被误判冲突，修正后用原空文件复测已配置并增加回归。四种新适配分别向测试进程传递开始、停止，收件箱 8 条且不含合成提示词；Antigravity 返回被动响应。单测含配置往返、外部冲突、取消、过时原件拒写、非目标精度保留和事件状态变化。
- 开发中修正括号、TOML 数值类型、动态按钮文本和两项 Clippy 诊断。最终 cargo fmt --all -- --check、锁定离线依赖的 workspace check / test（294 通过）、debug build、全目标 Clippy -D warnings 通过。
- 未实测真实 CLI、WSL 发行版写入、音频硬件、Pi 加载与高 DPI。新增桥接仅本机直启、UUID 会话、任务事件；不接管授权，不接收外部终端或 WSL 的 Hook，不代管 Grok 兼容开关。无第三方推送、方案命名和导入导出，遇外部状态栏拒绝接管；非原版全量等效。
- 回退：工作区仍 v8，新枚举 Kimi 旧版本可能无法读取。试用前另存工作区。先在原 EXE 路径、同一环境移除所装 Hook 和状态栏，再回退工作区与程序；必要时停用 CLI 后核对同目录的备份再恢复。仅工作区回滚无效。

# 侧边栏复核与应用内存 · TEMP · 2026-12-15

- 对照 SidebarSettingsPage、settings.css、settingsStore、TerminalStatusBarSettingsPage 和 app_memory.rs。Windows 扩展屏隔离开发窗 1574×973，核对[四列皮肤和八张统计卡](docs/workspace-sidebar-dev.png)、[七张资源卡计数与工具栏](docs/workspace-toolbar-dev.png)、[信息栏分组](docs/workspace-info-dev.png)及[内存悬浮说明](docs/workspace-memory-dev.png)。实测开启资源入口后看到 GPU 和进程排行；避免保存进程名截图。时间轴开关落盘，复测只保留单一入口。点击内存前后工作集即时读数 70 → 5 MB，不能保证持续下降。仅调用当前进程 K32EmptyWorkingSet；未在真实用户终端或高 DPI 上验证。
- 开发中发现时间轴入口重复、开关赋值间距触发 Clippy、信息栏分组括号缺失，均修正。最终 fmt 检查、离线锁定依赖的 check、build、workspace test（288 通过）和全目标 Clippy -D warnings 通过。新增旧布局、文件名提取和流式去重测试。索引排除 integration 子目录，计数器按源码和实窗复核。
- v8 旧 3/6 卡片按稳定 ID 扩展，保留原顺序和开关；旧程序不识别扩展布局，回退需还原试用前自行另存的 workspace.json。未打包。
- 仍有差异：工具和 Agent 卡显示本地清单、桥接开关及活跃子代理，不代表 CLI 已加载。变更仅取关联记录的 Codex 成功补丁和 Claude 编辑请求，不代表 Git 状态。趋势只取最近增量，非完整时间序列；项目用量仅匹配已选择来源中的工作目录。时间轴为 Hook 事件、后台任务为 Hook 运行/等待状态，不提供终端回放、全量后台作业或外部启动器精简模式。Hook 其他桥接和状态栏档案仍按下文边界。

# 工作区与集成 · TEMP · 2026-12-15

Windows 开发版，扩展屏 96 DPI，中文深色 1300×900、英文浅色 842×551。独立工作区、CLI Home、临时目录和替身进程，未操作原版窗口或真实账号。一次窗口最小化后停止该轮操作，另开隔离实例复测。

- [Hook](docs/workspace-hooks-dev.png)：关闭测试提醒，方向键和回车将 60 秒改为 61 秒。隔离 Codex 配置取消不写，移除任务组保留三项子代理事件，检查从 2/2 变为 1/2，备份与原件逐字节一致，重装恢复。分工具开关与折叠状态重开保留。替身通过独立通道调用开发版事件入口，任务开始、等待、从 PowerShell 点击返回 Codex、继续与完成提醒走通。
- [状态栏](docs/workspace-statusline-dev.png)：Codex 搜索 branch，替身收到 -c tui.status_line 和四个字段。Claude 第二行添加输出、切 Powerline、拖排后核对保存和临时 settings 的命令；合成输入经开发版渲染出 ANSI Opus、35% 和第二行 $1.23。
- [侧边栏](docs/workspace-sidebar-dev.png)：GPU 拖首、隐藏系统项、已开启过滤空态与恢复、暖米纸同时显示 Git 和统计。深色应用下 Git 仍用黑底，改为按面板亮度取色后复测无 Git 的错误态。
- [终端信息栏](docs/workspace-info-dev.png)：拖排今日 Token、切换显隐并核对落盘。合成 Codex 历史输入 1,253,000、输出 191,100，缓存 28,111 未重复累加；总量和 Codex 均显示 1.4M。修正费用小数过长后显示 $3.45。实机 GPU 和显存样本 38%、1.6 GB。

验证：cargo fmt --all -- --check、离线锁定依赖的 workspace check、test（286 通过，0 失败）、全目标 clippy -D warnings、debug build 通过。开发中补齐接口和锁文件，修复状态栏借用与格式问题；资源卡重排用例误将稳定 ID 当作下标，修正断言后复跑通过。未打包。

边界：未验证真实 CLI 版本、线上服务、系统提示音与闪烁、高 DPI 或其他硬件字体。仅本机 Claude Code / Codex；未覆盖其他桥接、外部推送、自定义音频、状态栏档案和全局安装、CPU 猫、Top 5 与完整趋势、推理强度和点击释放内存。

回退：仍为工作区 v8，兼容旧状态栏和信息栏字段，同版本不会自动备份，试用前另存工作区。若确认安装过 Hook，先在相同程序路径和 CLI Home 移除本次安装的组，再回退程序与工作区；仅恢复工作区不会撤销 CLI 配置。

# 工作台底部与设置入口 · TEMP · 2026-12-15

[工作台实窗](docs/workbench-footer-dev.png) · [供应商实窗](docs/provider-settings-dev.png) · [对照依据](.trellis/research/gpui-migration.md) · [回退说明](README.md#本地数据与卸载)

- **环境**：Windows 扩展屏 96 DPI，隔离目录与合成项目，按测试 PID 定向操作，不控制原版窗口或用户终端。标准 `target/debug/fardock.exe` 实测中文深色、英文浅色，常规窗 1181×760 和窄窗 842×551。未打包。
- **设置**：项目 test 已绑定 Studio，左树仍有简称，全局目录没有目标提示或当前项目绑定标签。设置左下角不再显示返回按钮；右上角 ×、Esc 分别回到工作台。开关隐藏终端栏不影响侧栏，重启验证显隐。点备份、统计、Hook、设置分别核对入口，检查 Hook 灯随本地通知开关变化。
- **工作台**：空态、活动终端（本地 Codex 替身）、右侧面板和窄窗核对底部布局。旧默认布局载入后，合成记录 1,253,000 输入 + 191,100 输出显示 1.4M，缓存 28,111 未重复累加。英文浅色无来源显示 —。实机 Windows 速率计数器首帧无值，复采上行、下行、盘读、盘写分别为 2,178 / 9,264 / 156,284 / 596,721 B/s；数值随负载变化。
- **验证**：修复首次格式检查发现的区间语法错误后，`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo build`（增量 26.93 秒）、`cargo test --workspace`（275 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings` 通过，除 fmt 外均使用 `--locked --offline`。覆盖布局迁移与保留、速率起步与格式、跨日用量。
- **兼容与限制**：仍为 v8。读取旧 `info`，与旧默认完全一致才替换布局；自定义布局保留，新增项不勾选。写回 `terminal_info`，较早的开发版会忽略该字段；同为 v8 不自动备份，试用前另存 workspace.json，回退用旧副本。今日统计受已选来源、时间戳和读取预算限制。未测高 DPI、真实 CLI Hook；本地备份指示不是云同步状态。

# 供应商、MCP 与 Skills 复核 · TEMP · 2026-12-15

[供应商实窗](docs/providers-dev.png) · [MCP 实窗](docs/mcp-dev.png) · [按 CLI 预览和离开提醒](docs/mcp-preview-dev.png) · [Skills 来源与安装记录](docs/skills-dev.png) · [对照依据](.trellis/research/gpui-migration.md) · [回退说明](README.md#本地数据与卸载)

- **边界**：仅 Windows 开发版 `target/debug/fardock.exe`（1.3.5 TEMP），没有生成或覆盖发行包。独立 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR 和合成工作区。扩展屏 96 DPI，校验测试 PID、窗口位置和非前台状态后定向交互与截图。中文深色 1510×960、英文浅色 842×551；图片为测试数据，部分截图裁剪或上下拼接。只读对照 CLI-Manager 源码和提交，未控制原版窗口。
- **供应商**：工作区默认 OpenAI · Studio 无法停用，DeepSeek 停用再启用核对落盘；悬停显示更多。通用 TOML 输入 `model = "shared"`，校验不保存；切侧栏出现放弃确认，Esc 后保存并重开。另用仅含本地测试替身的 PATH，从下拉选择 Codex，实际进程收到 `--profile studio`；在路由页确认改工作区默认为 DeepSeek，新建 Codex 进程收到 `--profile deepseek`，原标签保留 OpenAI · Studio。继承、模型映射、项目覆盖及密钥快照另由测试覆盖；没向真实供应商发请求。
- **MCP**：拖动后重开顺序 docs-index / calendar / tasks。两 CLI 独立选择。预览切换 JSON、TOML 与本地清单；外部内容不显示，也未新增备份。取消后原件不变。确认 Claude 写入、逐字节核对备份；Codex 确认前在测试文件追加注释，拒绝覆盖，重新预览再确认后保留外部服务和注释。关闭 calendar 后切到 Skills，选稍后处理，重启仍有待保存项且原生文件未变；再次切页、核对并确认，只移除 Codex 的 calendar，备份等于移除前文件，Claude 未变，自动继续到 Skills。另测从侧栏触发提醒和 Esc 返回。
- **Skills**：重排、重开、本地 SKILL.md 展开显示 2.1.0。行内选择 Codex 预览，取消未复制；确认后目标与源文件一致。单独修改合成目标，再次复制显示冲突、记录未写入，保留手改字节。通过 GitHub 公开接口实际安装 anthropics/skills 的 `skills/brand-guidelines`（main → `c82f95bc9d46711013adb11f692bcd915f559ce0`）至隔离库和 Claude 目录，核对正文相同；重启搜提交前缀只命中 1/4，展开显示来源、完整提交和复制记录。未声明版本不补造。
- **回归**：最初筛选 `al` 意外命中所有带 `local` 标签的行，排序测试失败。改为来源标签完整匹配，新增过滤后隐藏行不动、CLI 预览隔离、改名删除后待保存测试。新增只读预览时曾因 GPUI 元素类型不一致未通过检查，已修复。最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo build`、`cargo test --workspace`（271 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings` 均通过（除 fmt 外使用 `--locked --offline`）。最终增量开发构建 9.35 秒，非冷构建或打包耗时。
- **限制与回退**：仅非敏感 stdio 命令及本机 Claude Code / Codex；未测 CLI 真实加载、认证、高 DPI、中文 IME 和非 Windows。没有 Grok、HTTP/SSE、链接部署、卸载或自动恢复。通用配置采用转义输入与多行预览。工作区仍为 v8，旧版可能拒读新扩展字段；同 v8 不自动备份，试用前请退出并另存。回退用匹配副本；原生配置另按备份恢复，复制的 Skill 不随工作区回滚。

# 模型价格复核 · TEMP · 2026-12-15

[完整实窗](docs/model-pricing-dev.png) · [实操截图](docs/model-pricing-flow-dev.png) · [源码对照](.trellis/research/gpui-migration.md)。用户原图对照只存本机 `.codex/settings-audit-1215/`。只改价格页、识别与估算链路，未打包或覆盖发行版。使用 `target/debug/fardock.exe`，版本仍为 1.3.5 开发版、工作区 v8。**同为 v8 不会另做备份**，试用前退出并另存；回退用匹配版本的旧副本。[兼容与回退](README.md#本地数据与卸载)

- **环境**：Windows 扩展屏，96 DPI，按进程定向 PostMessage 与 PrintWindow；前台保护触发时停止，后续使用不激活窗口。独立 FARDOCK_HOME、CLI 目录、合成项目与历史；只读对照原版代码、提交与用户截图。中文深色 1510×960、中文深色与英文浅色窄窗（请求 820×540，含外框实测 842×551）。修复「…」再次点击重开及英文窄窗按钮折行，复测菜单开关、窄窗识别和同步候选；另检查滚动滑块、原价编辑、取消删除及 Esc 取消同步。
- **识别与同步**：空表首次读入 36 条参考价。4 个合成历史模型中缺价 3 个，搜索只剩 gpt-5.2，「同步缺失价格」仍请求匹配 3 个；本次公开 HTTPS 价表解析出 LiteLLM 5202、OpenRouter 435 条，匹配 2 个，no-price-sample 单列未匹配。下拉换到 azure/gpt-5.2，批量取消未写入候选，确认后共 38 条。另测单行刷新，批量报价过期被拒，重新同步当前范围得到 34 个候选后确认。
- **保存与重开**：另一个空工作区同步当前 36 个模型，确认 32 个、保留 4 个内置价；重启后搜源 ID 中的 gradient_ai 命中 3 条。首行来源 LiteLLM，源 ID 为 gradient_ai/anthropic-claude-3.5-haiku，四项金额 0.8 / 4 / 0.08 / 1，未报的缓存两项沿用旧值，磁盘记录含时间和缺项标志。未对真实用户数据执行修复。
- **费用链路**：隔离 CMD 标签手动关联合成 Codex 主记录，模型 claude-3-5-haiku，非缓存输入 3000、输出 1500、缓存读 3000；终端信息栏显示 $0.00864，追加使累计翻倍后约 4 秒变为 $0.01728。只计关联主记录完整行，含续聊前用量，不含子会话，不是全局今日统计。测试终端与窗口已关闭。
- **回归**：相同旧价和新报价输入，单条、批量分别验证未报缓存保留 0.25 / 3.75，明确 0 则覆盖为 0；写出再读，百万缓存读与百万缓存写合计分别为 $4 / $0。另覆盖清空不重建、旧表不混入参考价、双源失败与部分失败、日期版本与上次来源、识别 81 份而历史仍 80 份、重复/过大/取消、主记录半行和身份失效。每来源最多访问 8192 项、向下 4 层，单文件 24 MiB、扫描总计 128 MiB、用量最多 512 个模型，超限提示部分结果。
- **构建**：`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace --quiet`（257 通过、0 失败）、`cargo build`（开发版最后一次增量 14.27 秒）通过。Cargo 依赖使用 --locked --offline。未在真实账号上跑 CLI 自动采集或核对账单；断网用模拟源而非真实断网，未覆盖高 DPI、IME、所有主题或非 Windows。

# GitHub 安装 Skills、联网同步模型价格 · TEMP · 2026-12-15

[实窗截取](docs/online-extensions-dev.png) · [使用与回退](README.md#开发中--ai-与扩展temp) · [原版对照](.trellis/research/gpui-migration.md) · [索引限制](.codex/operations-log.md)。只做这两项，版本 1.3.5、开发工作区 v8 不变。未打包或覆盖发行版。main 无提交，origin/main 本地引用失效。

- Windows 扩展屏，独立 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR、合成项目及历史。开发版副本隐藏启动后按进程定位，用 PostMessage 和 PrintWindow 核对中文深色与英文浅色、1240×820 与约 830×590 窗口。前台保护触发时停止操作，恢复后台后继续。测试副本与临时数据已清理。
- 实际读取 GitHub 公开仓库 `anthropics/skills` 的 `skills/brand-guidelines`，提交 `c82f95bc9d46…`。核对错误输入、tree 链接、短名加子目录、取消重扫、F4 选择 Codex、正文与文件列表。第一次安装在单测与实窗均写入失败，最小复现为 Windows 目标父目录仅共享读导致重命名报错 32；改为发布时单独对父目录开放共享写、仍不共享删除，重新验证成功。入库、隔离 Codex、单独确认投放的项目 .agents 三处 SKILL.md 和 LICENSE.txt 分别核对 SHA-256 一致。重启后从 blob 链接重复安装，清单仍只有一个引用，隔离 Claude 中同名不同内容的文件未被覆盖。
- 实际同步 LiteLLM、OpenRouter，本次解析到 5202 和 434 条有效价格。实窗发现同源区域别名占满五个候选，调整排序及双源保留后复测。三个模型中两个有候选，确认前和取消后原价不变；下拉切换 gpt-5.2 到 OpenRouter，gpt-4o 使用 LiteLLM，确认一条覆盖、一条新增。无匹配的第三项保持原价。重启后来源回显，按合成历史 6000 非缓存输入、1500 输出、4000 缓存读复算为 $0.035。另测单行刷新、缓存复用、取消和窄窗单条预览。
- `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（249 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 通过；依赖使用 --offline --locked，应用实测访问公开 HTTPS 端点。单测另覆盖下载取消、危险路径与链接、Git 字节校验、写入冲突、重试、报价过期、单源和双源失败、免费变体及四类费率换算。
- 未连接真实账号，未执行下载的技能、验证真实 CLI 加载或核对账单。未做私有仓库授权、链接模式、自动更新或卸载；未实测 GitHub 限流、多包大仓库、弱网、IME 或高 DPI。Windows 之外未验证。

# AI 与扩展 TEMP 验收 · 2026-12-15

[实窗拼图](docs/ai-extensions-dev.png) · [操作与兼容性](README.md#开发中--ai-与扩展temp) · [原版参照](.trellis/research/gpui-migration.md)。本轮只更新开发版 `target/debug/fardock.exe`，Cargo 1.3.5、工作区 v8 不变，未制作发行包。仓库 main 尚无提交，origin/main 本地引用失效，无可比较的上游。索引抽查未命中新符号，使用 rg、源码、原版提交和运行结果复核。

- Windows 11 x64，三套合成工作区共五次启动。每次隐藏启动，再按 PID、HWND 确认位于扩展屏 DISPLAY2（96 DPI），定向 PostMessage、PrintWindow；前台保护触发时暂停，核对恢复后继续。中文深色 1594×922、829×593，英文浅色 829×593。使用独立 FARDOCK_HOME、临时目录、CLI 路径、项目及本地替身，未向真实账号或上游发送请求。测试实例和合成目录已清理。
- 供应商：同一「…」二次点击可收起、底部行菜单向上显示、键盘选项、复制生成新记录；工作区默认确认前及 Esc 不写。Claude 角色一键填充、Sonnet 1M、单独修改子代理、预览后保存，重启按子代理模型搜索命中。CLI Home 输入工具目录被拒，改选父目录后只检查不保存；保存不改历史，重开后单独采用来源，原合成 config.toml 未改。
- ConPTY → 替身 codex.cmd 实际回显手选目录下的 .codex 和 --profile studio；换工作区默认后，路由页显示旧 Studio / 下次 Prototype。通过新标签下拉再开 Codex，实际为 --profile prototype，原标签仍在。单测补充项目覆盖、删除保护、复制剥离密钥、Home 冲突与失效、Claude 子进程环境与临时文件、公共模型变化及单次映射。
- MCP 与 Skills：实窗逐项加参数、转 JSON、预览确认，复核工作区；未保存时点击侧栏和关闭设置被拦截，放弃后原定义在。受保护的 .codex 下模拟项目被拒；普通临时项目预览 1 项一致、2 项缺失，确认后 3 项一致，备份与原始字节一致。展开 SKILL.md、确认复制到 .agents/skills、比对文件，未写 .claude。未执行清单命令。
- 价格：合成 14,100 tokens；历史和供应商各产生一个缺价模型。用下拉及键盘切换来源，批量预览取消不变，重新确认后两个模型按各自来源落盘。另一工作区单条试算非法价格拦截，修正为 1.5 后，10,500 输入、1,600 输出、2,000 缓存读按 1.5 / 2 / 0.5 美元每百万估算为 $0.01995；删除分别测试取消与确认。开发中发现批量确认列宽挤在左侧、更多菜单二次点击重开、切分段标题跳动，修复后实窗复核。
- 最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（236 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 均通过。依赖使用 --offline --locked。开发中修复价格编辑借用、AppContext 导入、提示文字生命周期与测试模块顺序等编译和 lint 问题后重跑。
- **未覆盖**：真实 CLI 和供应商认证、实际 1M/角色支持及费用、原生目录选择器、剪贴板、中文 IME、高 DPI。本轮没有做全局配置接管、HTTP 中继和故障转移、cc-switch 数据库导入、在线价格同步或联网安装扩展。[具体范围](docs/功能清单.md)

# 子代理 TEMP 验收 · 2026-12-15

[实窗截图](docs/subagents-dev.png) · [使用及回退](README.md#开发中--子代理temp) · [原版代码和提交对照](.trellis/research/gpui-migration.md)。只更新开发版 `target/debug/fardock.exe`，Cargo 1.3.5、工作区 v8，未打包。后文旧版本的包、哈希和验证记录是历史快照，不表示当前保留有这些安装包。

- Windows 11 x64，扩展屏 DISPLAY2 96 DPI。四次启动分别使用隔离的 FARDOCK_HOME、CLI 目录、TEMP、Demo 项目和本地替身 `codex.cmd` / `claude.cmd`。窗口在非主屏后才定向 PostMessage 和 PrintWindow，操作时检查进程、窗口、范围和前台状态。一次检查未通过时停止操作，重新确认后继续。未向用户窗口输入、移动物理鼠标、操作真实剪贴板或更改真实 CLI 配置。
- 设置 → Hook：隔离的 Codex 配置检查后 Esc 不变；确认合并保留已有字段和 Stop 组，备份与原文件字节相同。三条命令均与替身使用的 PowerShell 调用一致。预览后改动文件，移除被拒绝且不追加备份；再检查并移除只去本程序的三组，原配置 JSON 等价。Claude 从无文件新建、移除后保留空对象和备份。英文浅色窄窗复核两个绝对路径，取消没有创建文件。未代为启用或信任。
- 真实 ConPTY → 替身 CLI → EXE 的 `--subagent-hook` → 临时通道 → 合成 JSONL → GPUI。只有启动事件不分屏；关闭开关并写入消息不弹，打开后收到事件才显示；追加、工具展开、执行记录、分支切换、Claude 同名 Explore / Explore #2、手动刷新链路和结束状态。Codex Stop 后延迟收起，手工重开不丢主终端。初测发现只读焦点时信息栏消失导致按钮偏移、退出有临时目录残留：保留信息栏、由主标签持有通道，复测窄窗关闭正常，后续三次正常退出临时通道目录均为 0。
- 中文深色 1594 × 922 / 829 × 593、英文浅色。宽窗手动切上下、窄窗自动上下。主终端保留 `KEEP-ME`；点只读区输入 `NOLEAK` 未送入主终端，关闭后可继续追加 `-AFTER`。历史显示 1 个 Codex 主会话、2 个子代理，可预览 Claude；在 Codex 标签重新关联时 Claude 记录没有「关联终端」，选 Codex 后回到原终端跟随，未新建终端。
- 最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（217 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 均通过，Cargo 依赖使用 --offline --locked。覆盖归属冲突、继承信息、加密占位、未完成行、裁剪、页面切换后迟到、待定过期、备份和历史统计。开发中修复编译可见性和测试模块顺序问题后重跑。
- **未覆盖**：真实账号和 CLI 版本是否发出对应事件、实际启用与信任流程、原生文件选择器、真实复制和 IME、高 DPI。CLI 需具备相应 Hook 和标准会话文件；内容窗口有上限，不保证完整日志或敏感正文脱敏。不支持 WSL、远端、仅父转录或真实子任务的控制。[具体范围](docs/功能清单.md)

# 基础偏好 TEMP 验收 · 2026-12-15

当时仅构建开发版 `target/debug/fardock.exe`，未改包版本、未打包。当次核验 1.3.5 发行 EXE、ZIP、安装包的 SHA-256 与下方 1.3.5 基线相同。[四页实窗拼图](docs/preferences-dev.png) · [原版依据和差距](.trellis/research/gpui-migration.md) · [配置回退](README.md#本地数据与卸载)

- Windows 11 x64，独立 FARDOCK_HOME、合成 Demo 项目和本机 CMD。按测试 PID 定向发窗口消息、仅截本次实例。扩展屏 DISPLAY2，96 DPI，1594 × 922 中文深色、840 × 596 中文窄窗、820 × 556 英文浅色。第三次启动检测到测试窗曾在前台，期间暂停定向输入；不能保证系统全程不切焦点。未操控原版、用户终端或剪贴板。
- 通用：开启低内存、刷新用量，实测 1,000 行上限提示与原 6,000 行设置并列；磁盘由单个 v7 变为 v8 和备份，核对旧文件字节相同。修正语言下拉把 Home/End 当作编辑键的问题，复测自动、英文和中文。
- 终端：禁用 WSL、添加具名本机 CMD、设为默认，验证新建和下拉。自定义 CMD 在 Demo 执行算式得到 7219。切回默认并停用自定义项后，已有两个标签保留，菜单隐藏；打开标签时移除受阻。重启回显禁用项，重进时重新检测；连点垃圾桶不直接删除，单独确认后相关记录移除。重新添加分配新 ID，右键项目「修改」设为显式 Shell；改全局为 CMD 后，受绑定保护且仍以项目 ID 对应的 Shell 启动。无效文件和空名不写入，修改后表单显示行内错误。
- 快捷键：Alt+P 改 F8，重启英文搜索 AI 可见 F8，单项还原。定向发送侧键按下和松开，实测两标签往返，保留原有输入。实际剪贴板复制、物理鼠标和 IME 未测。
- 模板：只填名称与描述保存全局模板，不显示填入动作；补上 `echo ${projectName}` 后仅向第二个 CMD 追加 `echo Demo`，未自动回车。切项目筛选为空，重启后全局命令还在。
- `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（186 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 通过。Cargo 依赖使用 --locked --offline。覆盖自定义 CMD 的真实 ConPTY 和项目环境、禁用/删除约束、路径和备份、作用域、冲突及存储统计。未启动第三方 Shell、真实 AI CLI 或 WSL；未实测系统文件选择器、注册表、跨屏拖动、真实备份还原。索引刷新仍有旧路径，使用 rg、源码和可执行验证复核。

# FarDock 1.3.5 验收记录 · 2026-12-14

Windows 11 x64，150% DPI，Rust 1.100.1 MSVC，8 jobs。对比正在运行的原版只取右栏，不发送键鼠事件；原版其他画面参考用户截图、源码和相关提交，不声称逐页操控过原版。[四页实窗](docs/preferences-135.png) · [空态与工具栏](docs/workspace-135.png) · [逐项差距](.trellis/research/gpui-migration.md#截图逐项复核)

## 测试与真实结果

- `cargo fmt --all -- --check`、`cargo check --workspace --offline --locked`、`cargo clippy --workspace --all-targets --offline --locked -- -D warnings` 通过。`cargo test --workspace --offline --locked --quiet`：**172 通过，0 失败**，最终运行 7.56 秒。覆盖旧 v7 与新增偏好、配色和真实网格颜色、回滚上限、按键优先级、模板作用域及目标失效。
- 从正式 ZIP 解压启动，使用独立 FARDOCK_HOME、临时项目、合成配置，只向本次测试进程发送窗口消息。1180 × 760 中文、1615 × 923 宽窗、820 × 540 浅色英文。逐页进入基础偏好，切英文、经典图标和 Nord 亮色，重启回显；选择跟随系统后同页展示两套选择。未改变 Windows 主题、系统语言或用户原工作区。
- 通用搜索 Arial，输入与背景相同的 #171616，保留选择并提示当前使用主题色，再重置。切换统计入口和低内存后，核对配置、右栏及终端回滚提示。CMD 输入未提交的 `echo FarDock-135`，切至 Nord 并让终端配色跟随应用，再切到浅色。3 次窗口采样背景依次为 #282c34、#2e3440、#fff5f3，同一条未提交输入仍在，启动记录始终只有一条。
- 终端页选择 Git Bash，扫描可执行文件后改回 CMD。未启动 Git Bash/WSL。设置终端 18 px、回滚 31,000、关闭标签悬停，选择文字色块，搜索 nord → Nord Frost。重启后新 CMD 网格使用对应配色及字号。检测只代表文件可发现，不代表发行版或 Shell 可启动。
- 快捷键录制「新建终端」时按 F11，冲突不写配置；随后按 F8，搜索 Git，返回工作台见空态提示 F8。按 F8 仅创建一个 CMD。直启 AI 换行和 Shift 路由用单测核对，未对真实账号、CLI 或所有 TUI 做兼容性测试。
- 右栏进入命令模板，新建全局、项目和会话模板，前两项重启保留。会话模板 `echo ${projectName}` 预览为 `echo FarDock`，填入后光标仍在命令末尾，无回车；取消输入、退出 CMD，该条模板消失，未序列化到工作区。
- 用保留的 1.3.4 ZIP 生成 v7 配置 → 1.3.5 调应用字号至 16，拖动期间未写回，松开后保存，项目、顺序及当前选择保持。终端字号设为 31，再用 1.3.4 读取并写回，变为 26，新增字段丢失。**切换版本前自行备份**，同 v7 不产生迁移备份。见[回退步骤](README.md#本地数据与卸载)。

## 发现与限制

- 下拉菜单原来会被窗口底部截断，再点触发器因先失焦后 click 而重开。改为相对锚点自动翻转并在按下时判断展开状态；复验语言/默认 Shell、方向键和 Esc。界面字体对比不足时不再渲染不可读的正文；主题与回滚的预览值、保存值和生效时机分别核对。
- 自动化最初遇到测试窗最小化、客户区为零、缩放后坐标偏离。只恢复测试 PID 并校对实际画面；一次回退脚本未观察到字号写入，增加拖前、拖中与释放后的截取后复测通过，首次未命中原因未确定。没有验证物理输入法组字、失去鼠标捕获、多显示器或系统实时变色。未实机安装或卸载，未做性能跑分。
- 静态检查过程中发现格式、测试模块导入和未使用导入，修正后全量复跑。收尾代码索引报告就绪但部分符号过期，使用源码、rg、测试和实窗核实，详见[操作记录](.codex/operations-log.md)。main 无提交、origin/main 本地跟踪失效，未同步、提交或推送。

## 1.3.5 产物

`scripts/package.ps1 -Profile release`，本地未签名。最后一轮复用依赖后 Cargo 25.28 秒、打包 12.20 秒；随后无改动 release 构建 1.87 秒，不代表冷构建。核对 EXE 版本 1.3.5、ZIP CRC 和文件清单、NSIS 解压载荷中的 EXE 和第三方声明字节一致。保留 1.3.4 两包，SHA-256 与上轮一致。

| 文件 | 字节 | SHA-256 |
|---|---:|---|
| target/release/fardock.exe | 21,059,072 | `36166EC91B3F75B6FFF184C632D9CCEC064F5B507FA9E27A289FAC162C42650B` |
| target/dist/FarDock_1.3.5_x64-portable.zip | 7,643,863 | `3AA7E5687D0B3EF809A69401863829678C1F7DC224B478AAD1A66D5B8C7A7A61` |
| target/dist/FarDock_1.3.5_x64-setup.exe | 5,526,311 | `DEA45BA054564F18B1BB577C9F3B5438ED4DD14390B9B5DF2B4865D7E35A48CC` |

# FarDock 1.3.4 验收记录 · 2026-12-14

Windows 11 x64、150% DPI、Rust 1.100.1 MSVC、8 jobs。全部用临时项目、隔离的应用目录、合成 JSONL 与替身 CLI，不读写真实账号和历史，不执行 MCP，不访问远程 Git。[窗口实图](docs/workflow-134.png) · [逐图进展和缺口](.trellis/research/gpui-migration.md#截图逐项复核)

## 测试和真实窗口

- `cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo clippy --workspace --all-targets --offline --locked -- -D warnings` 通过；`cargo test --workspace --locked --offline --quiet` **155 通过，0 失败**，运行 8.36 秒。对比上版新增 19 项，包含同路径不同项目、SSH、错误 CLI、用量去重和计费、文件冲突、暂存对象变更、签名与合并状态、MCP 同名冲突、备份和链接。
- 正式 ZIP 解压后，在 1180 × 760 窗口从设置打开历史、选择记录并核对。Codex 替身在项目目录收到 `resume <UUID>`，绑定示例配置后收到 `--profile team-demo resume <UUID>` 和项目环境，未沿用项目自定义 `--help`。Claude 替身收到 `--resume <UUID>`。取消确认不发续聊参数，工作区不含会话 ID。非原生来源只显示预览；在核对后替换源文件，启动被拒，恢复文件 → 重选会话 → 再确认后才启动。未验证真实账号或 CLI 是否接受并加载旧会话，续聊可能把历史发送给新供应商。
- 三份合成 Codex 记录同一 ID 只计一次：未缓存输入 4,400、输出 1,200、缓存读 4,000、写 0，总共 9,600，已定价部分 $0.022；铅笔进入对应模型的价格编辑。Claude 示例在 820 × 540 英文浅色窗口核对 1,381 Token、$0.003203 和续聊确认。统计限每来源最近 80 个文件，超限、缺价、截断与未知格式可能导致少计，不能代替供应商账单。
- 文件树 → AGENTS.md → 铅笔，多行输入中文和英文，保存后逐字节核对 UTF-8 与 CRLF。另一次保存前在磁盘写入 Newer，应用拒绝覆盖；退出时警告，Esc 取消退出后再按 Esc 确认放弃，预览和磁盘都保留 Newer。未验证实际中文输入法组字或多屏切换。
- 临时 Git 仓库只暂存 README.md，其他文件保留在工作区。输入中文提交说明，Esc 返回后分支仍未建立；再次核对并确认创建首提交，自动进入日志。用独立的 `git log`、`git ls-tree`、`git show` 核对标题、文件列表和内容。仅使用本地仓库身份，不运行 Git 钩子、不签名、不推送。提交前复核暂存树、HEAD 和分支；失败可能留下不可达对象。
- 右键项目进入扩展，在两个本地 MCP 定义中只选一个，预览无备份，确认后仅补入所选项、保留原项；同目录恰好一份 .bak 与原字节一致。复查不是 CLI 加载证明。该写入在独占句柄上完成，失败尝试恢复，不保证断电原子性；文件和备份都可能进入 Git。

## 发现与修复

- Windows 保存时目标句柄影响最终替换（错误 5）。改为在临时文件刷盘和复核后只释放目标文件句柄，保留父目录保护；释放和替换间仍有很短的竞态。模拟硬链接替换时父目录锁可能先阻止测试建链接（错误 32），按平台分支验证并发拦截或释放后复查拒绝。定向回归后全量复跑通过。
- 实窗发现最小宽度下模型表头换行、最小高度下计数挤出首屏；改用弹性列宽与短窗口收起来源卡片。取消退出后原文件输入焦点丢失，已保留。续聊失败不再提示通用目录错误，改为重选会话并重新核对供应商。自动化初次未命中 MCP 确认或价格入口，以实际窗口定位和页面到达检查复核。
- 两仓库基线及 FarDock 收尾代码索引遇到 Transport closed，使用 rg、源码、正式包与测试复核。SessionStart 已载入 1.3.4 清单。main 无提交、本地 origin/main 跟踪失效，不代表实时远端状态；未提交或推送本项目。

## 1.3.4 产物

- `.\scripts\package.ps1 -Profile release`：最后一次缓存构建 **24.67 秒**、打包 **12.39 秒**，共 **37.06 秒**，非冷构建。主程序 `target\release\fardock.exe` 文件版本 1.3.4。ZIP CRC、NSIS 解压负载中的 EXE 与许可清单均与发布目录逐字节一致。未执行安装、签名或远端发布。
- `target/dist/FarDock_1.3.4_x64-portable.zip` SHA-256：`AF078F0A2A80A064EA50F3C8E3E7D99287DC242B03F0D5F4220C9CF417FBAF24`
- `target/dist/FarDock_1.3.4_x64-setup.exe` SHA-256：`9EF0E7A7245E073E769747580631ED898448C21DFEFC9AEE2AA98689635AAF24`
- 两份 1.3.3 包哈希未变，配置仍为 v7。退出后可换回旧程序，回退配置不会还原项目文件、Git 索引和提交。MCP 合并可从同目录备份恢复。[升级与回退](README.md#本地数据与卸载)

# FarDock 1.3.3 验收记录 · 2026-12-14

Windows 11 x64、150% DPI、Rust 1.100.1 MSVC、8 jobs。以下均为隔离的应用配置、合成数据、临时 Git 仓库与本地替身，不对真实项目、账号或 CLI Home 做写入。旧记录在下方。

## 本轮验证

- `cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 通过；`cargo test --workspace --locked --offline --quiet` **136 通过、0 失败**，运行 8.16 秒。新增覆盖跨版本备份、密钥切换与损坏、分层优先级、项目扩展竞态、搜索与重命名、无 HEAD 与已有提交的索引操作等。
- v6 单密钥原文备份、DPAPI 密文不重封、v7 重载与加密 v6 备份导入通过。模拟坏密文或地址变化不能替换当前项。Codex 和 Claude 启动快照分别核对新旧值，参数、受管预览、工作区和 Claude 临时文件不包含专栏输入值。WinHTTP 回环测试核对切换后模型列表请求仅使用当前项。
- 解压正式 ZIP，在 1180 × 760 逻辑像素窗口操作[供应商详情](docs/keys-133.png)：新建两条、禁用再启用、切换、移动、取消删除、三层切换、绑定；两次启动和重启后，Codex 替身依次写入 B、A、A 标记。删除当前项并指定另一条替代，最后一条仍有项目引用时按钮禁用。留空改名确认落盘。未拿真实账号或跨机器验证认证。
- 正式包右击非当前项目进入项目扩展，取消后无写入；确认后仅目标目录生成 `.mcp.json` 和 `.agents/skills/demo-skill/SKILL.md`，内容回读一致，当前项目 ID 和目录未变。下拉键盘选择另一项目重新预览。另由测试覆盖 `.claude/skills`、同名冲突、来源变化与链接。文件一致不是 CLI 已加载，未执行扩展；写入中断可能留下部分文件。
- [正式包窗口](docs/projects-133.png)从右栏新建中文目录和文件，F2 改名后搜索并预览，重复创建提示冲突且原内容不变。Git 先取消再确认，独立 `git ls-files --cached` 确认仅指定文件进入暂存区，取消暂存后索引为空，原文件不变。外部进程在最后检查与 Git 取得索引锁之间修改同一文件仍存在竞争窗口。链接用例受 Windows 创建链接权限限制。
- 英文浅色、272 px 右栏复核空搜索、暂存确认、空密钥报错与项目扩展。未全量覆盖中文输入法组字、多屏、全部 CLI、长时间并发与意外断电。未覆盖项见[逐图记录](.trellis/research/gpui-migration.md#截图逐项复核)。
- 首轮编译发现分层预览括号与标签 ID 类型错误，修正后全量通过。实窗发现搜索高亮未铺满、Git 确认卡长路径断行，已修正并复测。首个扩展测试项目位于受保护的 `.codex` 内，按规则拒绝，换用独立临时目录验证；按钮位置调整后按窗口重新定位再核对磁盘。

## 1.3.3 产物

- `.\scripts\package.ps1 -Profile release`：缓存命中发布编译 27.20 秒，打包 14.95 秒，共 **42.15 秒**，不是冷构建。直接运行 `target\release\fardock.exe`，文件版本 1.3.3。ZIP CRC、NSIS 解压负载、主程序和许可文件逐字节核对通过。1.3.2 两份包的 SHA-256 与下方旧记录一致；未执行安装、签名、推送或发布。
- `target/dist/FarDock_1.3.3_x64-portable.zip` SHA-256：`F0B1A15CD97CB1B726C8744D64449100B0BE1C97E70844699885709483C9D1A2`
- `target/dist/FarDock_1.3.3_x64-setup.exe` SHA-256：`79D7DEE02460ECC4744C384E9F911A2D845C10DEA196E53533E5C401093058FB`
- SessionStart 已载入 v1.3.3 清单。索引刷新遇到 Transport closed，改用 rg、调用源码、测试和发布包窗口。main 尚无提交，本地跟踪 origin/main 已失效，不推断远端状态。[升级与回退](README.md#本地数据与卸载)

# FarDock 1.3.2 验收记录 · 2026-12-14

Windows 11 x64，Rust 1.100.1 MSVC，8 jobs。测试用独立 `FARDOCK_HOME`、合成项目、空 Git 仓库、合成 JSONL、隔离的 CLI Home 和本地 CLI 替身。未读写用户工作区、旧产品库或真实账号，未连接 SSH 主机或真实代理。

## 构建与回归

- `cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 通过。最终 `cargo test --workspace --locked --offline --quiet` **119 通过、0 失败**，5.46 秒（测试运行，不含编译）。覆盖原有终端、输入、Git、供应商等回归，以及快捷键冲突、模板目标、MCP 过期编辑、价格计算、SSH 参数、代理优先级、历史过滤、目录汇总等。
- 初次整合遇到恢复方法缺少父模块可见性，另有采到编写中的模板、MCP 入口导致符号未定义；修正后全量复验。真实窗口发现默认高度下导航截断、模型价格行未占满表格、通用配置单行输入框拉伸；已调整行距和布局，正式包复看。
- 合成存储测试验证加密备份往返、密文损坏、原文保留、错误配置拒写与恢复前另存。合成 v5 启动写回 v6，核对 `workspace.v5.json` 原文（单测）与字段（窗口）。未用真实用户配置演练恢复；未自动操作系统文件选择器完成整套恢复。
- 真实 ConPTY 运行本地替身，检查重读项目级代理覆盖、绕过列表、状态行参数且 Shell 不带 CLI 选项。未以替身结果推断真实代理转发、第三方 CLI UI 或认证成功。

## 真实窗口

- 正式便携 ZIP 解压后运行，1180 × 760 逻辑像素、150% DPI。[五组 17 页与文件树](docs/settings-132.jpg)均由实际入口打开。合成 Git 工作区展开 src，核对[目录图标、文件图标、箭头与 U 状态](docs/files-132.png)。项目右键有会话历史，区别于启动记录。
- 供应商目录禁用未绑定的本机引用后配置仍在，禁用 ID 落盘；公共配置提交非法字段显示错误，取消后保存合法 TOML，回读一致。合成历史点开后可见用户和助手消息。英文复核 SSH 主机、信息栏和开发者；深浅色、切换强调色与终端背景、新窗口重启回读。
- 在终端修改框打开最近参数，选择 SSH 主机和项目直连，保存后重启校验，显式打开工作目录没有自动连接。开发版另测 SSH 非法地址拦截后更正保存；四种价格录入、1,300 输入 Token 按 3 美元/百万试算显示 0.0039 美元，回读一致。
- 最终 ZIP 中新建 MCP 条目，预览 command 和 args 后确认保存，重启回读，不执行。通过设置启用 Codex 状态行和启动/退出通知，指定 Codex 代理及 localhost 绕过，重启后替身收到独立的 `-c` 和 `tui.status_line` 参数及对应代理、绕过变量；Hook 页面有启动和退出两项，统计页显示系统 CPU、内存、进程工作集。
- 未逐项跑真实键盘录制、中文 IME 组合、多显示器或所有 Shell；没有用全部真实 CLI 做兼容性测试。页面可打开不等于原版所有能力完成，见[逐图记录](.trellis/research/gpui-migration.md#截图逐项复核)。

## 交付物

- `.\scripts\package.ps1 -Profile release`：本机有缓存的最终发布编译 20.64 秒，打包 11.93 秒（合计 32.57 秒），不是冷构建。直接运行 `target\release\fardock.exe`，文件版本 1.3.2。核对 ZIP CRC、NSIS 解压负载和 EXE、许可文件逐字节一致；未实际安装、签名或发布。1.3.1 旧 ZIP 与安装包的 SHA-256 前后一致。
- `target/dist/FarDock_1.3.2_x64-portable.zip` SHA-256：`01BEFC2FFF730517C33B88F43CD3E29778B01F340899D72C520148174302F5EE`
- `target/dist/FarDock_1.3.2_x64-setup.exe` SHA-256：`C65D913D845D530D7E3CFE187D0CCEA44A14A6C7ED71FB7F57866DB9C230669F`
- 实测 SessionStart 输出包括 v1.3.2 清单导航。根索引重建后仍缺新符号，重试遇到 Transport closed，降级为源码、rg、构建与窗口核对。main 没有提交，本地 origin/main 跟踪引用失效；未提交、未推送。

---

# FarDock 1.3.1 验收记录 · 2026-12-14

Windows 11 x64，150% DPI，Rust 1.100.1 MSVC，并行度 8。使用独立 FARDOCK_HOME、隔离 CLI Home、合成项目与测试密钥，定向操作 GPUI 真实窗口。以下截图和最终请求测试来自正式 ZIP 解压的程序。

## 供应商与项目树

- [项目树实窗截图](docs/provider-tree-131.png)：同一路径六个项目，名称后分别显示「公司」「Amz」或不显示，悬停能看到完整的「Amz-东京」。检查长项目名截断、未绑定、置顶后重启和取消置顶、英文浅色 196 px 窄栏下的嵌套目录与不同 CLI。修复行路径提示遮住标签提示、异步追加供应商名后当前会话标签被裁切。另有单测覆盖默认工具不匹配时不显示。
- 右击非当前项目 test2 → 切换供应商 → 跟随默认 → 新增 → 单独绑定 → 改名，核对仅目标项目的 ID、当前项目保持不变、留空保留密文。重启点击 test2 的绿色按钮，测试启动器收到已保存的模型参数。单独占用 workspace.lock 后试保存：弹窗明确提示工作区不可写，文件字节不变。
- 从空目录[新增供应商](docs/provider-form-131.png)，分别用 Codex 裸回环地址与 Claude 带 /v1 地址，手动获取模型（GET /v1/models），键盘选择第二项，再逐行添加映射；保存后没有自动绑定，绑定后点新开，检查[配置预览](docs/provider-preview-131.png)、请求与恢复跟随。核对工作区和进程参数不含测试密钥明文。
- **真实 CLI + 本地模拟服务**：临时 .cmd 包装器转发 FarDock 生成的参数并补非交互测试选项。Codex CLI 0.177.4 实发 POST `/v1/responses`，模型 `mapped-model`；Claude Code 实发 POST `/v1/messages?beta=true`，模型 `local-claude`。两者认证格式、自定义 X-Check 与 User-Agent 均与期望一致。先验收回环 HTTP 400，再用 HTTP 200 流式模拟响应，两端 CLI 都输出 `OK_LOCAL_REPLY_131`。不代表任何外部账号、模型、代理或上游服务可用。
- 验证过程：初次 Claude 包装器的 Git Bash 路径和参数顺序有误；置顶回放中两次异步鼠标事件未可靠命中，改为同步发送移动和点击后核对重启前后 JSON；Codex 首次流式测试已收到回复但过早关窗超时，等待测试进程退出后完整复跑通过。Git 临时目录测试用系统 TEMP，放在仓内会被父仓影响。
- `cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo test --workspace --locked --offline`（**81 通过，0 失败**）和全目标 Clippy `-D warnings` 通过。含 v4 原件备份、旧引用、未就绪、绑定删除保护、公共配置合并、地址变化与密钥处理、启动快照和临时设置文件清理。

## 正式产物与范围

`scripts/package.ps1 -Profile release` 依赖已缓存、本包重编：Cargo 21.54 秒，打包 15.15 秒，共 **36.69 秒**，不是冷构建。核对版本、x64、346 个依赖、194 份许可和声明、ZIP CRC；两个包内的 EXE 和声明逐字节匹配 release。原 1.3.0 两个正式包 SHA-256 与下方历史记录一致。[v5 升级和回退](README.md#本地数据与卸载)。

| 正式产物 | 字节数 | SHA-256 |
|---|---:|---|
| FarDock_1.3.1_x64-setup.exe | 4,940,515 | `B35AF5242A24C9B26BD2D2D7D7CD9C1182D8300E68EC6BF6372A0D655FED6825` |
| FarDock_1.3.1_x64-portable.zip | 6,740,870 | `E2942BE9D0A4FDB2375E6D4F1F722E61C5F307E0EE31CE0DBBA0E4E41766B08C` |

未安装、卸载、签名或推送；未验证真实中文输入法、多屏、线上 HTTPS 服务和完整交互式对话。仅支持[项目级直连](docs/功能清单.md)，没有全局接管、工作树继承或协议转换。根代码索引刷新并抽查 tree_entry、put_managed、spawn_in_tab 等符号；SessionStart 实测加载 v1.3.1 功能清单。main 无提交，本地 origin/main 跟踪引用失效，无法计算领先或落后。

---

# FarDock 1.3.0 验收记录 · 2026-12-14

Windows 11 x64（10.0.26300），150% DPI，Rust 1.100.1 MSVC，Cargo 并行度 8。合成项目、独立 FARDOCK_HOME 和隔离 PATH，真实 GPUI 窗口用定向 Win32 消息操作。「结果」中的截图出自本次正式 ZIP 解压的程序；下方业务复测直接启动了与 ZIP 内逐字节一致的 release EXE。

## 结果

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked` 通过，**65 通过，0 失败**。覆盖工作区升级、备份冲突、回退、排序、终端启动与输入、MCP/Skills 本地清单、Git 命令与树结构。未新增产品依赖。
- [新建目录与右击菜单](docs/folder-130.png)：空 v3 工作区，点「新建」直接行内命名，首次写回 v4 时逐字节核对旧文件备份。右击目录新增终端；[CLI](docs/cli-130.png) 和 [Shell](docs/shell-130.png) 分开选择；合成 codex.cmd 收到两个参数 `--model`、`demo` 和配置的普通环境变量，再开 CMD 核对环境。重启后[编辑](docs/edit-130.png)回显，改名保存。蓝色建目录入口在开发版另验。
- [项目菜单](docs/project-menu-130.png)：运行中的项目改路径被阻止；另一同路径项目可以独立修改分组、路径、PowerShell，原会话仍在原路径输出。右击空白新增，输入不存在的目录报错。标签下拉切换 Git Bash 和 CMD 后分别核对输出文件。开发版和正式版均走过 Git Bash。
- [Git 变更树](docs/workspace-130.png) 右侧工作区：临时 Git 仓库按修改类型筛选、展开/折叠、查看 README 未暂存差异。切到[日志](docs/git-log-130.png)：核对六条提交、引用和相邻父子连线、作者、本地时间、父提交、右侧目录及每文件增删行数。依次折叠 git 子目录、src 整棵子树，再选另一提交和 develop 分支，内容同步改变，HEAD 保持 main。输入 Shell 搜索并选中结果，Esc 返回后原 CMD 命令未混入搜索词。另验英文浅色窄窗、空 HEAD、无提交时切换项目和标签。
- [命令模板](docs/templates-130.png)：创建、保存和填入当前 CMD，确认未回车前未生成文件，按回车后输出是当前项目名。[供应商目录](docs/providers-130.png)：查看[生效配置](docs/provider-details-130.png)，应用后核对项目绑定 ID。检查 MCP、Skills 分页与默认 Shell 下拉，键盘更换默认值并核对配置。
- 调试阶段纠正了下拉偏移和 Git 列宽不对齐；供应商预览与基本信息页的应用按钮高度不同，按实测位置复跑通过。部分并发启动时 Win32 PrintWindow 返回失败，未当作截图成功；正式版 Git Bash 与空仓切换这两组改为串行核对进程、配置和输出文件。空仓无报错的视觉空态在开发版另有截图与单测佐证。
- 代码图谱：根目录重新索引后可检索 editor_pick、spawn_project、load_log、commit_file_row、append_tree 等新版符号；单独 src 索引 ready 但结果旧，未作为验收依据。SessionStart 实测载入 v1.3.0 功能清单。工作区 main 尚无提交，本地跟踪的 origin/main 不可解析，不能计算领先/落后。

## 供应商业务复测

**历史结论：v1.3.0 不具备原版的新增供应商能力，以下两处错误在 v1.3.1 已修复，见[新验收](#供应商与项目树)。** [原版调用链与验收边界](.trellis/research/gpui-migration.md#供应商业务复核)。使用 `target/release/fardock.exe`、独立的工作区与 CLI 配置目录，`codex.cmd` 替身只记录收到的参数。不使用真实账号、线上请求或用户配置。

1. **[项目树和启动判断不一致](docs/provider-mismatch-130.png)**。同一目录建两个项目，默认均为 Codex。项目 A 只给 Claude 绑定 Claude-A，左树却在 Codex 图标旁显示 Claude-A；右栏 Codex 为「跟随 CLI 默认配置」，进程收到 `[]`。对照项目 B 绑定名称为 Codex-B 的 Codex 引用，确实收到 `--profile "nonexistent-b"`，并不代表 profile 存在。[树行](src/tree.rs)会跨工具回退，[启动](src/workspace.rs)则按实际工具查找。
2. **[写入不可用仍提示已保存](docs/provider-save-130.png)**。在临时工作区预先占用 `workspace.lock`，从右栏切换并新增 Example-A。顶部有配置占用警告，底部却先后提示「配置已切换」「已保存」。退出后配置文件字节没变；解除占用再启动，新增项和新绑定均不存在。[编辑器](src/editor.rs)及[绑定操作](src/providers.rs)没有等待[写入结果](src/workspace.rs)。应区分未保存、写入成功与仅本次生效。

补充验证：FarDock 供应商/引用/ConPTY 筛选测试 7 项通过。CLI-Manager 的 `nativeProvider{ConfigView,Editing,GlobalView,CatalogSelection}.test.mjs` 共 12 项通过；另在内存运行原版回调，替换 React 状态与平台调用，核对 7 组场景：空密钥、正常创建及编辑、创建失败、第二步失败后按原 ID 重试、模型查询迟到、按工具重置、右栏预览与路由分支。未验证原版真实数据库写入、全局应用或实际 API 流量。另一次从空供应商列表开始的新增测试因窗口尺寸变化中断，未计为通过。

## 构建与升级

缓存命中依赖、仅编译本包。开发版 Cargo 14.63 秒、打包 18.45 秒；正式版 Cargo 16.75 秒、打包 11.07 秒，合计 **27.82 秒**，不代表首次冷构建。脚本核对产品版本 1.3.0、x64、344 个依赖和 192 份许可/声明；开发与正式版 ZIP CRC、安装包压缩载荷内 EXE 和许可均与 Cargo 产物逐字节一致。产物在 `target/dist`，保留旧版。首次写回自动备份，退出全部实例后可换回旧包及对应备份，详见[升级与回退](README.md#本地数据与卸载)。

| 正式产物 | 字节数 | SHA-256 |
|---|---:|---|
| FarDock_1.3.0_x64-setup.exe | 4,697,818 | `B74693F6413667BE3E3E5CCC4C53B32D243BFDAC6A24597E8DE82006AF6DC386` |
| FarDock_1.3.0_x64-portable.zip | 6,394,844 | `2E9EC7D13D8C949E582DD0BD723C853192BB08AAD3FAD2F28E01461B62402B30` |

**未覆盖**：未签名、未安装或卸载、未推送。未使用真实账号、远程 Git、第三方 CLI 服务，未实机验收 WSL、PowerShell 7 交互及跨显示器、真实中文输入法。未自动操作原生文件选择器；扩展导入、导出、Skill 扫描与限制由临时文件测试覆盖，不代表 CLI 已安装扩展。Git 仅本地只读，不含写入、同步远端或完整多线合并图。参见[功能清单](docs/功能清单.md)。

---

# FarDock 1.2.0 验收记录 · 2026-12-14

Windows 11 x64（10.0.26300）、150% DPI、Rust 1.100.1 MSVC、Cargo 并行度 8。窗口验证从正式 ZIP 解压启动，用定向 Win32 消息操作真实 GPUI 窗口，核对截图、退出码、配置和进程输出。使用独立的 `FARDOCK_HOME`、临时项目、Git 仓库及隔离 PATH，未改动真实配置、账户或旧仓库。

## 交互和数据

- 运行 `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`，均通过，**43 项测试通过**。包括 150 层目录往返、损坏树拒绝写入、排序和同级重名、迁移与备份冲突、编辑器过期选择结果、供应商检索、ConPTY 与 Git。
- [工作台](docs/workspace-120.png)：核对中文暗色与英文浅色标题栏、最大化/还原、最小化/还原、带会话退出确认、折叠侧栏、窄窗、临时 Git 仓库未暂存差异。按顺序同步发送移动和命中消息，拖动、最小化、最大化、关闭四个区域连续四轮返回 2、8、9、20。异步模拟偶有命中客户区，GPUI 按当前悬停状态判定，未替代实体鼠标测试。同步探针后一次附加截图调用失败，标题栏状态和主题由独立的完整启动测试覆盖。
- [目录菜单](docs/folder-menu.png)：空工作区建两个目录并把其中一个拖入另一个；另从 v2 分组创建子目录、行内改中文名称、折叠、修改颜色、在目录内新增同路径终端。无效路径拒绝创建。按目录停止时取消后原 CMD 可输入，确认后再批量启动。删除目录后保留 8 个项目、6 条记录，直接子项提升一级。
- [拖放排序](docs/tree-drag.png)：拒绝移入自身后代，移动非空目录及其子树、拖至空白及标题回根、同级排序、移入单个项目、Esc 取消拖动和新建。期间活动 CMD 仍保留原变量。实测 v1、v2 原件备份；用拖动后的 v3 配置重启，核对顺序、父级与折叠操作，不自动重开会话。最初一次重启点击未触发断言预期的折叠，固定测试进程 DPI 上下文后同位置复测通过。
- [项目菜单](docs/project-menu-120.png)：修正路径提示遮盖菜单项。右击另一项目取消后原 CMD 可输入；从同路径的另一个项目选择供应商，仅该项目变更。用临时 `codex.cmd` 核对新启动收到 `--profile "review"`，恢复跟随后不再带参数，切回原 CMD 变量不变。未调用真实 AI 服务。
- [设置 → 供应商](docs/providers.png)：按名称筛选、Enter 打开详情、Tab 切换到[生效配置](docs/provider-details.png)，比较应用前后启动参数，点击应用并核对当前项目绑定变更。右栏快捷切换与独立设置共用绑定数据。

## 耗时与产物

本机单次结果，已有依赖缓存，未新增依赖，未重测冷构建。最后一次修改树、菜单和拖动预览后，`cargo build --locked` 开发增量 7.44 秒（含链接）。`scripts/package.ps1 -Profile dev` 命中缓存，Cargo 1.69 秒 + 打包 10.92 秒；默认 release 仅重编 fardock，Cargo 13.91 秒 + 打包 12.39 秒，共 **26.30 秒**。

检查版本资源、ZIP CRC、解压 NSIS 有效载荷，开发和正式包中的程序与许可清单均与各自构建结果逐字节相同。许可清单含 344 个依赖条目、192 份许可及声明，不等于法律审计。保留的 1.1.0 正式包 SHA-256 与下方旧报告一致。

| target/dist/ | 字节 | SHA-256 |
|---|---:|---|
| FarDock_1.2.0_x64-setup.exe | 4,504,957 | `7BDFB94A6FF2F4B717800690D0911060A99AF47232358AE993835F9DAECECB3B` |
| FarDock_1.2.0_x64-portable.zip | 6,105,439 | `FD3C1AB8390F5591AA24562389676AD55DC795B9441E0219F8EAA6DBAE7CA58F` |

**未覆盖**：实体鼠标拖窗贴靠、多屏切换、实体中文输入法候选窗、原生文件选择器、剪贴板、真实 AI 账号与完整 TUI、长时间压力和安装/升级/卸载。包未签名、未安装或发布。设置只引用已有本地配置，不是密钥管理或全局热切换。[升级与回退](README.md#本地数据与卸载)

---

# FarDock 1.1.0 验收记录 · 2026-12-14

Windows 11 x64（10.0.26300）、150% DPI、Rust 1.100.1 MSVC、Cargo 并行度 8。依赖版本沿用首版。全部窗口场景使用隔离的 `FARDOCK_HOME`、临时目录和合成项目。通过定向窗口消息操作真实 GPUI 窗口，核对截图、参数、文件、配置和退出状态；未安装或对外发布。

## 第二版实测

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked` 通过，**35 项测试通过**。包括真实 ConPTY 输入与重绘、目录边界、异步过期结果、真实临时 Git 仓库、供应商参数、相同路径不同 ID、配置升级/冲突重试/回退及未来版本保护。
- 从正式 ZIP 解压启动，验证首次空态、设置导航、语言与浅色。使用旧版项目列表升级，验证 `workspace.v1.json` 与原始字节相同。再次启动读取 v2 项目、绑定和折叠层级，不自动重开终端。另以同一 release 程序验证损坏 JSON 不会因切换主题而被覆盖。
- [项目菜单](docs/project-menu.png)：右击未激活项目后 Esc，原 CMD 仍接收输入；右键切换指定项目的供应商、克隆同目录配置并编辑分组，重启后单独取消绑定、确认与取消删除引用、置顶、移除副本。核对原项目与文件不受移除影响。通过菜单选中两个项目后批量启动，按项目清空启动记录，其他记录保留。
- 在子进程隔离 PATH 放置 `codex.cmd`、`claude.cmd` 替身。核对绑定时传入指定参数，恢复跟随后不再传入旧参数，切回原项目的活动 CMD 仍保留原变量。非法 profile 被拒绝，缺失的 Claude 文件显示启动失败且未写成功记录。未使用真实 CLI 或密钥。
- [工作台](docs/workspace.png)：真实临时 Git 仓库，测试展开子目录、二进制提示、未暂存 Diff、未跟踪文件的中日文预览、项目切换。向下分屏两侧分别写出标记，验证焦点和进程状态；拖动左右分隔线核对保存宽度，缩窄窗口验证终端与工具栏仍可见。
- 运行 `scripts/package.ps1 -Profile dev` 和默认 release，核对产品版本、ZIP CRC、解压 NSIS 有效载荷。两种配置的 EXE 和第三方许可清单均与对应 Cargo 产物逐字节相同，清单 344 个依赖条目、192 份许可/声明文本，不等于许可审计。

### 本机耗时与产物

已有构建缓存，以下各一次，不是冷编译或跨机器保证。dev 多模块增量编译（含链接）5.90 秒；复用 dev 产物测试打包 Cargo 1.89 秒 + 打包 9.66 秒；正式打包仅重编 fardock，Cargo 10.58 秒 + 打包 9.08 秒，合计 19.66 秒。没有新增依赖，本次未重测清空依赖缓存后的全量构建。首版冷构建条件见下。

| target/dist/ | 字节 | SHA-256 |
|---|---:|---|
| FarDock_1.1.0_x64-setup.exe | 4,427,612 | `9A006AF7455F197DB63BDB49F7D16D36B47D2C5036D0EB6E2E891BC5DE7DBB8E` |
| FarDock_1.1.0_x64-portable.zip | 5,986,563 | `B87FB3A73D1189332F3C070333F23D6598BA2C3B8BC67EE020D875795500348E` |

**未覆盖**：真实 AI 账号、在线供应商或完整 TUI、外部 CMD 弹窗、原生目录/文件选择对话框、系统剪贴板、实体输入法组词、多屏切换、长时压力、签名及安装升级卸载流程。文件树与 Git 面板只读。配置回退条件见 [README](README.md#本地数据与卸载)。

---

# FarDock 1.0.0 验收记录 · 2026-12-14

环境：Windows 11 x64（10.0.26300），150% DPI，Rust 1.100.1 MSVC，Cargo 并行度 8。依赖以 Cargo.lock 为准，测试使用临时目录和合成项目。主程序、便携包和安装包已在本机生成，未签名、未安装、未推送。

## 验收结果

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo test --workspace --locked`（16 项）、`cargo clippy --workspace --all-targets --locked -- -D warnings` 均通过。
- 两路真实 CMD / ConPTY：含中文和空格的路径、输入隔离、调整列数、退出码 7、另一会话存活。Windows PowerShell 使用 `-NoProfile -NonInteractive` 输出 500 行，未消费重绘通知时队列仍只有 1 项，终端文本按序保留 500 行。
- 其他自动化用例覆盖按字节拆分的 UTF-8 / ANSI、宽字符、键盘模式、粘贴边界、网格搜索与回绕、Unicode 编辑、分屏布局、Git 工作树、配置读写与并发锁、损坏和未来版本保护。
- 从正式 ZIP 解压后启动真实窗口（[首次启动截图](docs/home.png)），用定向窗口消息驱动，检查截图、临时文件、退出码和配置。覆盖切换中英文及浅色、窄窗口、错误路径、损坏配置不覆盖、查找命中及未命中、退出查找后继续输入、会话退出及原位重开、退出确认。
- 在两个项目中分别启动 CMD，切回第一个项目时保留原进程的变量。分屏两侧设置不同变量，重开左侧后右侧仍输出原值。点击启动记录创建新进程；从已保存的配置重新启动后恢复选中项目但不重开终端。取消移除保留记录；确认后移除该项目及其记录，磁盘文件仍在。
- 在子进程的隔离 PATH 内以临时 `codex.cmd` / `claude.cmd` 验证两个按钮各自启动正确的本地命令、工作目录及记录。另测无 Codex 时的退出码、PATH 提示和重开入口。这不是对真实 AI 服务或 TUI 的验收。
- 安装包与便携包均实测生成；检查产品版本，解压 ZIP、校验 CRC，读取 NSIS 压缩数据流，两种包内的程序及许可清单与相应 Cargo 输出逐字节相同。正式 ZIP 只含 `fardock.exe`、`THIRD-PARTY-NOTICES.txt`。清单来自 Windows Cargo 元数据（344 个依赖条目，含构建依赖），不等价于法律审计。

### 复测关键交互

使用新建临时目录设置 `FARDOCK_HOME`，准备两个无敏感内容的本地项目。以启动参数打开其一，选择 CMD 测试；通过「打开项目」加入第二个目录。左右分屏分别执行 `set MARK=Left`、`set MARK=Right`，切换项目再切回，分别执行 `echo %MARK%`，应只输出各自的值。左侧 `exit 7` 后点「重新启动」，右侧变量应保留。查找 Right 后按 Esc，键盘应回到终端。退出再打开，核对项目、记录和零活动会话。不要把测试目录指向现有配置。

## 构建基线

单次本机测量，非各机器保证值。无前端编译、独立守护进程或 Web 资源阶段。开发用 `cargo run --locked` 即可；无需为看界面改动而生成安装包。

| 场景 | 结果 |
|---|---|
| 冷 release：`cargo build --release --locked --offline --timings --target-dir target/measure-v100` | 空目标目录、本地已有依赖源码，1 分 54 秒；Cargo 计时报告中主程序单元 4.73 秒。此后仅补快捷键说明及配置错误文案，正式包已重新生成 |
| 只改 `src/ui.rs` 后 `cargo build --locked --timings` | 4.26 秒，只编译 fardock；跟踪该次构建子进程，link.exe 约 1.38 秒，已包含在前述耗时内 |
| 测试打包 `.\scripts\package.ps1 -Profile dev` | Cargo 缓存命中 1.39 秒 + 许可、NSIS 和 ZIP 7.56 秒；开发包用较快的压缩方式 |
| 正式打包 `.\scripts\package.ps1` | 依赖已缓存，只重编 fardock，Cargo 5.94 秒（含链接）+ 打包 8.37 秒 |

不把依赖下载、工具链安装计入冷构建，也未在同样条件下对旧应用做对照。原系统默认 Rust 1.97 编译 GPUI 时遇到 E0658，改为仓库级工具链后通过。窗口测试最初的模拟按键释放标志及两处坐标有误，按 Windows 消息规范和实际截图修正后重测通过。

## 本次正式产物

`target/dist/` 在 Git 忽略范围内。重打包可能改变时间戳与哈希。

| 文件 | 大小 | SHA-256 |
|---|---:|---|
| FarDock_1.0.0_x64-setup.exe | 4.04 MiB | `5D12111D279482D11A6F5F6FE71AF3C0E89AC269F4E63DC207E99FED90AA0E95` |
| FarDock_1.0.0_x64-portable.zip | 5.44 MiB | `124A211E8BF06A406EA89FA5C19025EBB314020AE6FFA8D6D1D2A2C34BAF6F39` |

## 未覆盖

未走真实账户及模型调用、完整交互式 AI TUI、PowerShell 7、实体键盘与中文输入法候选窗全流程、系统剪贴板往返、原生选目录对话框全流程、多屏 DPI 切换、长时间压力测试或安装升级卸载实机测试。对外发布前建议在干净 Windows 环境重点补测上述场景和签名。其他平台未验证。
