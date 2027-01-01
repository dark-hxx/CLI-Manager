# CLI-Manager 插件开发工具（v1）

这里是可单独复制的 SDK，不依赖 GPUI、桌面主程序或在线服务。Python 3.11+ 的命令行工具负责创建工程、检查清单、打包和本地联调；原生插件另需支持 Rust 2024 的工具链。只有临时开发签名需要 Python `cryptography`。SDK 的 Cargo 工作区和宿主分离，避免改插件时重编主程序。

## 创建和试用

以下命令从 SDK 的上一级目录执行，工程及输出目录可自行替换，不会覆盖已有工程和包。

```powershell
python plugin-sdk/plugin.py init demo-cards --kind declarative --id demo.cards
python plugin-sdk/plugin.py check demo-cards
python plugin-sdk/plugin.py pack demo-cards --output output
```

打开主程序设置 → 插件 → 本地安装 → 选择本地目录 → 选择 `output` → 安装 → 启用。在命令面板、终端标签右键或底部状态栏点击 Hello，会出现由宿主显示的消息。选择 `--kind resource` 则只登记静态资源，不注册命令。

```powershell
python plugin-sdk/plugin.py init demo-hello --kind native --id demo.hello
python plugin-sdk/plugin.py check demo-hello
python plugin-sdk/plugin.py smoke demo-hello --command greet
python plugin-sdk/plugin.py pack demo-hello --output unsigned
```

- `check` 检查模板、载荷路径与限制、贡献项引用和版本，不运行插件。最终验收以宿主和发布审核为准。
- `native` 工程自带 SDK 代码、Cargo.toml、Cargo.lock、src/main.rs；不用让别人安装宿主源码。改动 ID 后也要更新源码中传入的 ID；改版本时同步 plugin.json 和 Cargo.toml，再在工程中运行 `cargo check` 并提交更新的 Cargo.lock。
- `smoke` 对普通原生命令实际构建并在临时工作目录中发送四条基础 v1 请求（订阅时另发 hostContext），使用设置默认值，检查握手、ping、指定原生命令、退出响应及退出码。若命令名变更，相应替换 `--command`。终端命令用下文的独立通道。这不是完整的宿主、沙箱或逐条超时仿真。**构建、测试和运行都只应针对可信工程**，构建脚本也能执行代码。
- `pack` 以 `cargo build --locked --release --bins --target ...` 构建唯一的原生二进制，输出 `<id>-<version>-<target>.fdplug`。默认构建本机版本，可指定 `--target windows-x64`、`darwin-arm64` 或 `darwin-x64`；Apple Silicon 构建 Intel 版需先安装 `x86_64-apple-darwin` target。其他跨平台构建请在目标系统进行。非原生输出 `universal`。
- 默认不签名。**自己构建的未签名原生包可在普通版「本地安装 → 开发者与信任」开启开发者模式后安装**。要上架到插件市场，用[投稿说明](https://github.com/dark-hxx/CLI-Manager-plugins/blob/main/community/README.md)里的工作流在自己的仓库发布未签名的包，签名由市场目录提供。不要把私钥、缓存或本地调试数据放进仓库。

## 原生插件本机联调

从完整仓库根目录开一个独立临时 PowerShell，准备好上述工程及 `cryptography` 后执行：

```powershell
$pub = python plugin-sdk/plugin.py pack demo-hello --output local-test --dev-sign
if ($LASTEXITCODE -ne 0) { throw "签名失败" }
$pub
```

`--dev-sign` 只在内存中生成一次性 Ed25519 密钥，标准输出是公钥，标准错误是包路径。将公钥粘贴到「开发者与信任」并核对确认，然后从本地目录选择 `local-test` → 安装、启用，再手动启动。切换 Compact greeting 后再次调用 Hello 比较结果。每次重新签名需新输出位置和新公钥，无需开发者模式或重编宿主。试用后移除临时信任；不要将开发公钥带入正式构建。

## 协议

工程根目录 `plugin.json` 是 UTF-8 JSON，使用 [v1 清单](../docs/本地插件.md) 字段，去掉自动构造的 `files` 和 `target`；原生插件还应去掉 `entry`。静态载荷仅从 `payload/` 收集，入口、截图等相对该目录，原生入口由工具写入 `bin/plugin.exe` 或 `bin/plugin`。不要把配置秘密放进载荷。不可用链接、父目录、同名或大小写冲突路径。发布市场另有包大小等限制。

[原生示例](examples/hello.rs) 通过 `clim_plugin_sdk::serve(id, version, handler)` 接收命令和插件自己的布尔设置，回调可以持有状态。普通命令响应必须为 1–360 字节的单行文本，需在 5 秒内完成。协议保留 stdout，禁止在其中打印日志；stdin EOF 和 shutdown 都应正常退出。主程序不会向插件传入终端正文、凭据或文件路径。

需要接收智能体聚合状态时，改用 `clim_plugin_sdk::serve_with_activity(id, version, handler, |state: clim_plugin_sdk::Activity| { /* 更新视图 */ })`，声明 `{"key":"host.agentActivity","title":"Follow agent activity","default":false}` 设置。由用户手动开启。普通插件继续使用 `serve`，无需改动。详见[协议](../docs/本地插件.md#进程与通信)和[桌宠示例](../examples/plugins/desktop-pet)。

## 宿主协商示例

```powershell
python -B plugin-sdk/plugin.py init sample-host --id example.context --kind native --host
python -B plugin-sdk/plugin.py smoke sample-host
python -B plugin-sdk/plugin.py pack sample-host --output target/sample-host
```

在隔离数据目录按本地开发流程安装，启用、启动、执行示例命令；开启分享后再执行，比较状态。模板通过 `serve_plugin` 的上下文回调获得 `HostContext`。`supports` 表示宿主支持已请求的能力，`granted` 表示用户另行授权，二者不同。详见[能力与授权](../docs/本地插件.md#能力与授权)。smoke 模拟可选能力缺失，不调用真实宿主。

该示例还生成 `locales/zh-CN.json` 和 `locales/en-US.json`，并用 `meta.icon: "activity"` 选择宿主图标。以中文资源为例：

```json
{
  "name": "宿主信息",
  "command.greet": "查看宿主信息",
  "status.text": "宿主信息",
  "setting.compact": "精简信息"
}
```

保持插件运行，切换宿主语言及浅深主题，再执行同一命令。标题、设置与状态栏跟随语言；[原生回调](examples/host.rs)读取 `ctx.presentation`，用当前语言报告浅深色、强调色和分享状态。声明为可选能力时应处理缺失快照。只用宿主内的命令、设置等声明式入口，无须原生进程即可使用翻译及图标。完整字段及回退规则见[主题、语言和图标](../docs/本地插件.md#主题语言和图标)。

## 通用终端后端

```powershell
python -B plugin-sdk/plugin.py init demo-console --kind native --terminal --id demo.console
python -B plugin-sdk/plugin.py check demo-console
python -B plugin-sdk/plugin.py smoke demo-console --command greet
python -B plugin-sdk/plugin.py smoke demo-console --command console
python -B plugin-sdk/plugin.py pack demo-console --output local-test
```

模板包含普通 RPC 进程和[独立交互控制台](examples/terminal.rs)，共用一个二进制。`greet` 测普通命令；`console` 测二进制握手和响应格式，发送调整尺寸与断开请求并检查进程退出，不向任意后端注入按键。在可信隔离环境中按上文方法安装、启用、启动插件，通过终端标签右键「打开插件终端」确认新建，再输入 `help`、`echo 你好`、`size`，调整窗口后重试 `size`，最后 `exit`。示例只实现内建命令，不运行系统 Shell，不需要第三方服务。

原生清单必须把 `terminal.provider.v1` 列入 **requires** 而非 optional，并在 `contributes.commands` 中声明如 `{"id":"console","title":"Open plugin terminal","action":"terminal","confirm":true}`。不新增 permissions。每次确认只为该命令新建独立终端，插件不会因此获得其他终端的输入、输出、项目路径或凭据。子进程只处理自身会话，不能向普通 JSON-RPC 进程的标准输出发送终端帧。

没有额外参数时走原有 RPC；子进程参数为 `--clim-terminal-v1 <command-id> <cols> <rows>`。先调用 [terminal::launch](src/terminal.rs)，校验命令后 `accept()` 一次，发送握手并获得可分别交给两个线程的读写端。每帧是 **1 字节 ASCII 标签 + 4 字节大端无符号载荷长度 + 至多 65536 字节载荷**，帧边界不保证与 UTF-8 字符或 ANSI 序列对齐。

| 方向 | 标签与载荷 |
|---|---|
| 宿主 → 插件 | `I` 非空输入；`R` 列、行（两个非零 u16 大端）；`D` 空，断开；`T` 空，明确终止 |
| 插件 → 宿主 | `H` 空，首帧；`O` 非空输出；`C` 单字节 0 只读 / 1 可输入（默认）；`X` i32 大端退出码，最后一帧 |

独立终端提供者须自己检查实际输入权，不能仅依赖 `set_writable` 阻断已在途的输入。收到断开或干净 EOF 时释放本次连接并退出，不据此结束持久远程会话；只有明确终止或后端实际退出才报告结束。不要记录按键、正文或凭据。

## 声明式面板入口（commands.v2）

生成不依赖状态栏的[运行环境面板](examples/panel.rs)，从卡片和命令面板打开：

```powershell
python -B plugin-sdk/plugin.py init demo-panel --id demo.panel --kind native --panel
python -B plugin-sdk/plugin.py check demo-panel
python -B plugin-sdk/plugin.py smoke demo-panel --command open
python -B plugin-sdk/plugin.py pack demo-panel --output local-test
```

核心声明如下。显示文字和图标属于命令，位置、显隐和顺序属于挂载。调整它们后只需更新插件，无须为单个插件重编已支持该能力的宿主。

```json
{"requires":["commands.v2","host.services.v1","ui.panel.v1"],"contributes":{
  "commands":[{"id":"open","title":"View runtime","icon":"server",
    "action":{"type":"open-panel","panel":"runtime","presentation":"panel",
      "reuse":"singleton","activation":"onDemand"}}],
  "menus":[{"location":"plugin-card","command":"open","order":10},
           {"location":"palette","command":"open"}]
}}
```

仍通过 executeCommand 按命令 ID 分派，返回 Reply::Panel 或符合能力声明的 LivePanel。宿主校验面板、操作与权限；smoke 只检查基本响应。完整位置、兼容和启动规则见[声明式命令入口](../docs/本地插件.md#声明式命令入口)。

## 主题包

用 `init --kind resource` 建项，声明 `ui.themes.v1` 并在 `contributes.themes` 写颜色，三个颜色就能成为一个主题。`plugin.py check` 会检查颜色格式、深浅和对比度，宿主安装时再按推算后的完整配色检查一次。字段见[主题包](../docs/本地插件.md#主题包)，示例见[内置主题包](https://github.com/dark-hxx/CLI-Manager-plugins/tree/main/plugins/cli-manager.themes)。

## 交互面板与项目绑定

原生清单声明 `host.services.v1` 和 `ui.panel.v1` 后，使用 `Reply::Panel(Panel { title, body, qr, actions })`。按钮为 `PanelAction { id, label, confirm, paste }`，后两个布尔值在 JSON 中默认 false。宿主独立绘制，二维码只编码字符串，不执行或打开它。

- UTF-8 字节上限：标题 100、正文 600（可换行）、可选 QR 512、按钮名 120；最多 16 个操作，ID 为 1–64 个字母、数字或 `._-`，同页唯一。
- 用户选择后触发 `panelAction`，例如 `{"action":"refresh","text":null,"binding":42}`，SDK 分发至 `Plugin::panel_action`。除下述受管组件操作外，只可回复新面板或短消息。取消、失焦、关闭没有回调。即使声明 paste，也必须经用户当次确认才能获得剪贴板单行文字（最多 4096 字节）；不得记录文字或在错误信息中反射它。应用端不代清空系统剪贴板。
- 原生面板或终端提供者可声明 `workspace.binding.v1`。仅做项目交互的面板无需注册终端命令，也不会因此获得终端能力。选中项目后，`executeCommand` 通过可选的数字 `binding` 调用 `Plugin::bound_command`，面板回调带相同值，独立终端子进程从 `CLIM_PROJECT_BINDING` 读十进制值。仅是本工作区内的项目编号，不是路径、令牌或权限证明。启动侧须重查目标归属、身份和控制权。无项目时用原 command，旧插件的 RPC 和子进程环境不变。
- 操作授权绑定当前进程、项目与一次面板结果；替换、重启或停用后不得复用。示例：[独立 Tap Code 适配器](../examples/plugins/tap-code/)。

### 确认式项目交换与受管组件

- **1.5.13 起可选**：同时要求 `component.package.v1` 和 `runtime.component.v2`，并声明可选 `component.upgrade.v1`。仅在 HostContext 报告支持时提供显式确认按钮 `component.upgrade`，否则仍分步操作。用户授权一次 GitHub 资产下载、核验、更新并重启。首次回复必须是具体资产请求或普通面板/消息，不得直接请求独立启动。仅成功取得文件后，插件核验并暂存，确认本机状态仍适用，才可在本次 `releaseFile` 返回一次 `Reply::Component`；宿主复核包并固定以 `component.restart` 调用该插件，结果走 `componentResult`。失败、迟到或重复回调不得重启。旧操作的授权不变。

下列保留 ID 只能由当前面板的 `confirm:true` 非粘贴按钮触发。宿主显示授权范围，按项目和面板一次性消费，不接受定时轮询或输入控件冒充按钮。

- `workspace.projects.v1` 依赖面板和 `workspace.binding.v1`。SDK 在 `panel_action` 前调用 `exchange(Vec<ProjectRef>)`。`workspace.sync` / `workspace.all` 只交付当前 / 用户确认范围内非 SSH 项目的 id、name、path，以及可选的 group（从外到内的文件夹名称）、tool（默认工具）、icon、color，按项目树顺序排列（合计 60 KiB 内）；`workspace.resume` 仅交付当前项目 id。无供应商编号、密钥、启动脚本或其他环境。
- 从 1.5.7 起，`workspace.selection.v1`、`workspace.projects.v1` 和 `ui.panel.inline.v1` 同列为必需能力时，`workspace.all` 仅交付用户在宿主勾选的子集。`live.boundProjects` 为已绑定的项目 ID（最多 8192 个），仅作显示提示，不预选也不授权。旧插件未声明时，`workspace.all` 仍要求确认全部范围。
- `runtime.component.v2`（Windows，1.5.7 同版重打）：与 `ui.panel.v1`、`host.services.v1` 一起列入 `requires`。`component.start`、`component.restart`、`component.listen`、`component.stop` 都须使用显式确认按钮，宿主只在本次授权后附带 `component:true`。停止由普通插件直接完成，不能申请独立进程。旧版 v1 声明仍可识别，但宿主不再执行 `Manage` / `Recover`。
- 启动、重启及监听切换可返回 `Reply::Component(request)`。宿主重新核验插件包，仅以固定参数 `--clim-component-v2` 调用该包自身的 EXE，在插件存储目录运行。标准输入为 `{"action":"component.restart","request":{...}}`，操作由宿主绑定，插件自定义对象只传必要的非敏感状态，不能传密钥。标准输出只能写 `{"error":null}` 或 `{"error":"简短错误"}`（单行错误 ≤512 字节），进程须正常退出。两帧各 ≤1024 字节，最多 155 秒；宿主将结果经 `componentResult` 回调面板，不递归授权。旧宿主不支持 v2。
- Rust 插件在终端 / 面板分派前调用 `component::serve::<Ticket>(|frame| …)`；返回 true 时直接退出。Ticket 用 `deny_unknown_fields` 限定字段；SDK 检查动作、长度、标准输入输出和错误格式。插件仍须核对实例、票据与真实状态。SDK 只分派与上次动作请求匹配的一次 `componentResult` 或 `releaseFile`；迟到的回执返回 Stale operation，不再次执行。
- **只授权可信原生插件**：独立入口以当前用户身份运行，不随面板 Job 回收，可留下后台服务。不能指定另一可执行程序、命令行或环境；不提供代理凭据或 CLI 密钥。若桌面所在 Job 不允许独立启动，在停服前拒绝。插件负责实例识别、停服影响、监听、版本与脚本校验、就绪复核、回退和清理；退出面板与停止服务必须区分。

- `component.package.v1`（Windows，1.5.7 同版重打）必须与 `host.services.v1`、`ui.panel.v1` 一并声明在 `requires`。与 `runtime.component.v2` 的启停权限独立。1.5.5 以来由宿主安装的旧入口已停用，旧插件须升级，宿主不会回退到内置安装脚本。
- 确认 `component.check` 后返回 `Reply::GithubRelease { repository: "owner/repo".into(), asset: None }`；确认 `component.install` 或 `component.update` 后设置 `asset: Some((tag, file_name))`。可提前返回面板拒绝操作。宿主只构造 GitHub Releases 列表（前 20 条，4 MiB）或单个资源请求（128 MiB），沿用市场代理，不接受任意 URL、命令、路径或请求头。代理凭据不发给插件。原生插件自行传输时可直接返回面板，已授权的安装和更新请求最长等待 320 秒；宿主不会代为访问插件给出的任意 URL。
- 成功回调 `releaseFile {path}`，失败为 `releaseFile {error}`。Rust 的 `Plugin::release_file` 接收结果。路径仅本次回调有效（最长 100 秒），插件应核验可信散列或签名、检查安装状态、部署并直接返回面板或消息。不可把下载成功当作核验通过。确认 `component.uninstall` 后插件本地处理，禁止申请下载。以上操作均不启动常驻服务，宿主不解释插件发布版本或执行下载的文件。只安装可信原生插件。
- 当前源码已撤下 `provider.import.v1`、供应商映射和凭据交付。旧包如果必需该能力，须更新插件；不可仅从旧清单删声明。请同步构建 SDK、宿主及插件，原生终端不再收到供应商环境。

### 动态面板

附加声明 `ui.panel.live.v1`（依赖上述面板和宿主服务）后，可返回 `Reply::LivePanel(panel, Live { controls, poll, expires_at, ..Default::default() })`，旧版 `Reply::Panel` 不变。示例为面板响应中额外的字段：

```json
{"live":{"controls":[{"type":"section","label":"连接"},{"type":"toggle","id":"enable","label":"开启","on":false},{"type":"choice","id":"net","label":"网卡","selected":"wifi","options":[{"value":"wifi","label":"Wi-Fi"}]},{"type":"input","id":"url","label":"地址","placeholder":"https://"}],"poll":"status","expiresAt":1800000000000}}
```

- 路径控件需在 `requires` 声明 `ui.panel.path.v1` 和 live 面板能力。例如 `{"type":"path","id":"archive","label":"本地安装包","directory":false,"extension":"zip"}`；目录用 `directory:true` 和空扩展名。扩展名限 16 位 ASCII 字母数字，不含点，留空不限类型。只在用户点击或按键触发时打开系统单选对话框，选定后校验扩展名，再经 `panelAction.text` 交付绝对路径。取消、面板已过期或目标项目变化时不发送。插件负责校验内容与用途，选文件不等于授权安装。
- 声明 `ui.panel.dashboard.v1`（依赖 live）可加 `dashboard: {"sections":[{"side":"left","title":"内核","body":"在线","items":["refresh"],"qr":false}]}`。1–12 张卡片，左右列 left/right，窄窗转为单列。所有按钮及控件（合计 ≤56，声明 `ui.panel.records.v1` 的宿主放宽到 ≤200，不用 section 控件）须恰好引用一次；禁止引用轮询；有二维码则仅一张卡片声明 qr。布局不授权操作。协商到 `ui.panel.rows.v1` 后可加 `"aligned":true`，让左右同序的卡片同排等高；信息行可带 `"status":"online|busy|error|offline"`，按“圆点 + 名称 + 内联操作 / 说明”两行显示，不能与 `copy`、`action` 同用。未协商时不要发送这两个字段，宿主会拒绝整个面板。每卡信息行默认 ≤12，需要更多行（≤32）或在 `status` 行内放改名输入框时，把 `ui.panel.records.v1` 放入 `requires`；整个面板仍受 64 KiB 单帧限制。
- `ui.panel.inline.v1` 和 `ui.panel.dashboard.v1` 都要放入 `requires` 才能启用原地交互。此时所有 panel 响应须包含完整仪表盘，包括错误和进度，不返回二级菜单。`live.busy: true` 必须配合 `poll`，此时只授予只读轮询，不接受按钮或输入。未声明 inline 的旧插件不要发送 `busy`。
- 同时使用 inline、项目交换和受管组件时，`workspace.sync` / `workspace.all` 的确认范围包括本机 Core 登记、绑定和授权设备访问。宿主展示实际目录，提交时再次检查快照；插件仅处理此次授权的目录，跳过冲突，不再分步请求相同授权。
- 普通面板最多 8 个控件，与按钮合计不超过 16。控件、按钮、轮询共用唯一 ID；选项 1–24 个，值使用同一 ID 格式且不可重复，selected 必须在其中。选项回传其 value；输入框由用户编辑并确认后才发送单行 text，开关不带文本，插件根据原状态处理。敏感变更请另行展示影响并请求确认。
- `expiresAt` 为 Unix 毫秒，过期隐藏二维码；服务端仍须检查有效期。`poll` 约每两秒发一次无文本回调，编辑或展开选项时暂停，面板关闭即停止。轮询仅可查询状态，不能申请授权或执行变更。每次回调消耗一次授权，需继续刷新时在返回的面板重新声明。

## 插件菜单和确认

复用宿主命令列表，无须调用系统菜单。可声明 `ui.menu.v1`、`ui.confirm.v1`；`--host` 模板的 `review` 命令示范 `confirm: true`。

## 插件设置表单

原生包声明 `settings.form.v1`。混合字段使用 `serve_plugin` 和 `Plugin::command`，从 `Fields` 读取 `Field::Switch`、`Field::Choice`、`Field::Number`。旧方法继续只接收布尔值。见 [示例](examples/host.rs)。

## 插件 Hook 事件

`--host` 示例由 `Plugin::events` 接收批次，在用户执行命令时报告计数。订阅 `events.agent.v1` 时同时声明 `host.context.v1`、`agent.activity.v1` 与 `permissions: ["agent.activity"]`；以 `ctx.granted("agent.activity")` 为准，撤销后清除旧显示。

## 插件宿主服务

原生插件声明 `host.services.v1`。使用 `Plugin::command` 返回 `io::Result<Reply>`，例如 `Ok(Reply::Settings)`、`Ok(Reply::Copy("1.0.0".into()))`。普通提示用 `Ok("Done".into())`。旧布尔型回调仍返回字符串。服务是对单次用户操作的响应，插件不能主动向宿主写请求或假定用户一定确认。

### 开发和发布前检查

1. 从 [宿主示例](examples/host.rs) 开始。只声明实际使用的能力。缺可选能力、未授权或撤销时降级，清空旧状态，不借普通设置申请权限。不要依赖安装位置或固定版本号猜测功能。
2. 宿主内的操作使用宿主菜单、确认和表单，不为同一入口另做系统弹窗。静态文案用 `locales`，动态文案按当前语言生成。验证窄窗口、切换主题、失焦、外部点击与 Esc。
3. 本地依次执行 `check`、`smoke`、`pack`。示例可用 `python -B plugin-sdk/plugin.py smoke sample-host --command copy` 校验返回格式；它不接触系统剪贴板。安装后再验证命令效果、取消、重启、升级、撤权、禁用与卸载；不能用模拟回应代替实际效果。
4. Hook 只消费批次、汇总与遗漏数，不记录终端内容，不依赖每个中间状态都能收到。联调时从真实受管终端触发回调，而非只向插件写模拟消息。
5. 只使用自己的工作目录，退出和 stdin EOF 时释放资源。原生插件仍有当前系统用户权限；审核依赖和子进程。按[上架说明](../plugin-store/README.md)更新版本、审核并签名。

## SDK 自检

```powershell
cargo test --locked --manifest-path plugin-sdk/Cargo.toml
cargo clippy --locked --manifest-path plugin-sdk/Cargo.toml --all-targets -- -D warnings
python -B plugin-sdk/test_plugin.py
```
