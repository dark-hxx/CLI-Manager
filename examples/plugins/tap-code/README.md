# Tap Code · 手机接入（Windows x64，本地预览）

**0.11.1** 支持 Core 676 的 API 等级 2，也支持 668 的等级 1。先升级插件，再更新内核。按双方声明的最低等级判断兼容性，协议版本和绑定的内核身份仍须匹配。

**0.9.0** 需要支持 commands.v2 的主程序 1.5.8 或更高版本。控制面板入口由本插件清单声明，与底栏独立；也可从命令面板打开。没有更换内核或迁移数据。开发包不用于覆盖已签名的市场安装。

[0.8.0 Windows x64 市场版](https://github.com/GAMPA228/FarDock/releases/tag/plugins-51950643819-1) 沿用 0.7.0 的独立项目面板能力。首次从无签名本地包切换，请按[在线版说明](../../../docs/本地插件.md)先更新含市场公钥的主程序，保留数据换装插件。无需更换 Core 或手机应用。支持官方或兼容 Core（协议 1，Core API level 1）。这是非官方插件，不附带内核或其他桌面客户端。

**从 0.6.0 或更早版本升级**：先升级主程序（不能只看 1.5.7 版本号），关闭旧插件终端标签，再更新插件并保留插件数据。插件负责下载、部署和管理内核，宿主提供通用传输与单次确认的独立入口，不创建登录任务。默认仍为官方 pre-0.0.4。可以指定同管理协议的自编译版本；保存设置或检查更新不会切换正在运行的程序。

服务管理只支持默认目录内精确匹配的官方 pre-0.0.4 和本地 pre-0.0.4-fardock.308cf6c 镜像，以及经本插件核验安装的兼容包。自编译版不开放自动签发设备令牌。重启前会再次确认进程身份与会话影响，状态未知或有会中断的会话时拒绝操作；切换监听失败时，只有未发生并发编辑才回退，且确认原服务已退出、没有新实例时最多尝试一次恢复启动。退出桌面、禁用或卸载插件不会自动停止服务。要停服请先在面板操作。

## 使用

1. 确认主程序支持不声明终端提供能力的原生项目面板，再按[本地安装与信任](../../../docs/本地插件.md)安装、启用插件，点击「打开控制面板」按需加载。旧构建即使同为 1.5.7 也缺少路径控件。未签名开发包仅用于可信本机验证。本机回环连接选择目录后先预览，点击「确认添加目录」才向 Core 登记（已配对设备将可访问），远程连接仍应提供远端路径。
2. 从底栏 **Tap Code** 或插件详情打开「控制面板」。**不用先查本地端口**。Windows 默认受管安装会按当前系统账户的进程和实际监听地址检测运行中的 Core，不扫描端口。发现已核验构建（目前为 Windows x64 pre-0.0.4 / 656）后，选择「授权 FarDock 访问整个内核（7 天）」并再次确认。此操作调用已校验的官方程序为 FarDock 创建独立设备，可访问该内核全部项目和会话，不是单个项目授权。打开插件不会自动创建设备。若签发后连接失败，请在官方工具中检查并撤销多余授权。
   - **离线安装**：在「内核管理 → ⋯ → 从本地安装包安装」选择 **本地安装包 → 选择 .zip**，直接打开系统文件选择器，无需填仓库、版本或路径。识别包内 `tap-code/release.json`，缺失时按标准文件名识别版本。自动计算 SHA-256，旁边有同名 `.zip.sha256` 时核对；二者匹配不等于发布者可信。请另与可信来源比对后确认保存。保存不会自动切换。安装、暂存和切换步骤同在线包。只接受本机磁盘，拒绝共享目录、链接及裸 EXE。
   - **版本与下载来源**：在「内核管理 → ⋯」选择 GitHub Releases（仓库和版本）、自定义地址（公开 HTTPS ZIP 直链和版本）或本地安装。切换来源、修改版本或地址后需重新核对摘要。取消编辑丢弃草稿，恢复默认后需保存。来源只保存在插件目录的 `core-source.json`，不要填账号、令牌或签名链接。
   - 不填路径或直链即请求 GitHub Release `core-<版本>` 下的 `tap-code-core-<版本>-windows-x64.zip`。可填写同仓库的 GitHub Release 地址覆盖标签和文件名，仍走宿主的市场代理。其他 HTTPS ZIP **由插件直连，不跟随重定向，也不使用宿主代理**。直链不参与版本检查。
   - **检查更新**：即使上次用了本机 ZIP，也可以在面板的「更新来源」选择自维护版（`GAMPA228/tapcode`）、官方版（`tapaixx/tapcode`）或其他公开 GitHub 仓库。更新来源不是手机端的开发 / 预览频道。展开下拉选项可核对仓库，已连接时在「内核管理 → ⋯ → 版本详情」查看完整版本和内核地址，再确认检查。插件将仓库选择单独保存在 `core-channel.txt`，不覆盖安装来源。未指定时，优先沿用非官方来源仓库；否则已安装的 `-fardock.` 版本默认使用自维护版。仓库没有可用版本时不回退到官方版。连接本机时也会读取 Core 已缓存的同频道更新提示，不在后台自行向 GitHub 发请求。
   - **选版本**：取最近 20 条发布中的 `core-<版本>`，识别 `tap-code-core-<版本>-windows-x64.zip` 或 `tap-code-kernel-<版本>-windows-x64.zip`。查看版本、大小（如有）和变更摘要。Git 修订号不按大小判断新旧；跨版本线、降级都必须手动决定。除内置官方包外，在线选用需 GitHub 资产提供 SHA-256。请从独立可信来源核对；摘要缺失时可通过手动来源填写可信值。选用只针对本次操作，取消或编辑安装来源即清除。
   - **应用与回退**：内核运行时确认「校验并暂存」不会停服；连接本机后另行确认「重启并应用」。关闭面板后仍可通过「应用已暂存版本」继续；取消切换不会删除文件。新服务未启动且能排除其他实例时尝试恢复原版本；PID 或运行状态不明时不强杀。可验证的上一个版本会显示「回退至」。只切换程序，不还原内核数据，升级前自行备份。停服时确认切换后需手动启动。
   - 官方 pre-0.0.4 使用内置摘要。自编译版使用单独版本号，必须从可信渠道核对 ZIP 摘要，不能只相信下载站。ZIP 不超过 128 MiB，解压不超过 200 MiB、1024 项；`tap-code/` 下必须包含 x64 的 `tap-code-server.exe`、与官方 656 兼容且校验通过的 `tap-code.ps1` 和 `uninstall.ps1`。不接受裸 EXE。安装生成受当前用户 DPAPI 保护的版本和程序校验记录，启停再次核验。此记录不能防御同一用户下的恶意程序，也不是发布者签名。
   - 只管理 Windows x64 默认目录 `%LOCALAPPDATA%\tap-code`。首次安装须确认。新装默认监听 127.0.0.1:3001，已有配置沿用；不注册开机启动，不自动运行。保留旧版本目录；切换失败尝试还原版本指针。缺少有效回退记录时须手动重新指定原包，已存在的版本必须通过复核，不覆盖同名目录。旧版 pre-0.0.3 仅作为升级来源。未知安装请用原安装工具。停服后卸载会清理程序及相应 PATH 入口、登录任务，保留配置、数据、授权和 Profile；卸载插件本身不卸载 Core。
   - 启动前先核对左侧「内核管理」的版本和监听地址，再点「启动内核」。非回环地址会恢复网络访问；HTTP 为明文传输，仅在可信网络启动。未显示启动入口时请在官方工具中核对运行状态、版本和监听网卡，再点「重新检测」。自定义路径、其他版本、远程内核可用「手动连接」：核对内核的根地址，在对应主机的官方管理工具中为 FarDock 生成有限期设备令牌，再粘贴令牌本身。**不要使用供应商密钥**。建议关闭剪贴板历史和跨设备同步，用后立即清空。
   - 加密记录仍为插件数据目录中的 `connection.dpapi`，由当前 Windows 账户保护，不能防御同一用户的恶意程序。再次打开面板会核对在线状态。授权过期后重新连接同一内核保留项目绑定；换内核前需显式清除旧记录。
3. 连接后，左侧「内核管理」下方显示「项目」。已在 Core 登记的项目可直接在手机打开，不必为了读取历史再绑定。在本机回环连接下，点「导入桌面项目」选择要登记的项目；单独登记可用「项目 → ⋯ → 登记当前项目」。导入默认不勾选，支持搜索、全选、反选和清空。核对范围后在宿主确认框选择「同步并绑定」，只登记目录和名称，不复制对话或项目文件。取消不分享；执行时关闭面板不会取消登记。
   - 同一目录复用 Core 项目，不覆盖冲突绑定。SSH、无效路径和匹配不唯一的项目跳过。「项目 → ⋯」中，未绑定时点「绑定已有项目」，已绑定时点「管理绑定」，才显示当前项目、目录和切换选项。编辑时可以添加目录，或从更多菜单解除本地绑定。远程内核只能使用远程目录。**设备能访问内核的全部项目；解除绑定不会移除 Core 项目或撤销设备。** 要取消手机访问请在「已授权设备」撤销。
   - 当前绑定置顶并显示目录，绑定失效时提示重新选择。项目超过一页时可按名称或路径筛选、清空、翻页。在「内核项目」下拉框选择并确认绑定，或粘贴 **Core 主机上** 已存在的目录，添加后选中绑定。不会上传本地项目文件，不向 Core 注入宿主 Hook、启动命令、项目环境或供应商。
   - **供应商由两端独立管理**。在 Tap Code 设置中选择配置。新建使用 Core 默认；历史如有关联记录，Core 优先复用原配置；运行中的会话保持不变。旧映射仅保留用于兼容回写，不再参与启动。此前导入的 Core 配置不会被自动删除。
4. **接续同一段对话**：先结束桌面本地 CLI，保持电脑和 Core 在线，FarDock 可以退出。手机在同一项目的历史里续聊；结束手机上的 CLI 后，回到 FarDock 本机历史页刷新，在原项目里继续。只关闭手机应用不等于结束会话。
   - **历史与审批**：桌面用 FarDock 自带的「会话历史」，手机用 Tap Code 的项目历史。手机直接向 Core 查询和续聊，运行中会话与审批在手机处理。插件不加载历史、不代为启动 CLI，也不接管本地 PTY。
   - **找不到历史时**：核对项目路径和 Core 进程的用户、环境。Core 默认读 `~/.codex/sessions` 和 `~/.claude/projects`，设置了 `CODEX_HOME` 或 `CLAUDE_CONFIG_DIR` 时以其为准，不会自动使用 FarDock 的额外来源。兼容 Core `82a5e71` 每工具每项目至多 200 条、全局 300 条；旧内核还可能遗漏长日志。重复登记不能补齐这些记录。
5. 在控制面板右列（窄窗向下滚动）查看「网络连接」和「已授权设备」。有可用地址时可在网络卡片直接扫码配对或选择 HTTPS 配对；二维码与核对信息在该卡片下方按需出现，打开面板不会申请新授权。设备行末「⋯」可撤销其他设备访问，操作前核对名称和标识。旧宿主未协商 `ui.panel.rows.v1` 时仍平铺操作，不能使用行内复制。
   - 正常连接时点「修改网络」展开设置。「刷新网卡」重新读取本机接口，数量超限时优先保留当前地址与 VPN 网卡。配对期间先完成或取消配对再切换连接方式，HTTPS 不可用时不会降级为 HTTP。已授权设备按最近活动排序；撤权时复核设备身份。
   - 同一可信网络：选手机可达的 Wi-Fi / 有线网卡或双方已接入的 NetBird / Tailscale 网卡（Windows 仅报告通用驱动时显示为 `WireGuard · 网卡名`，如 `WireGuard · wt0`），开启「允许局域网访问」。确认目标 IP、原端口和重启影响，再确认执行。仅支持上述服务管理范围内的默认受管 Windows Core 与配套脚本；只绑定指定私网 IPv4 并保留回环。**HTTP 为明文，局域网设置会保留**；不建议在公共网络使用。插件不改防火墙、不启用中继。必要时只在专用网络放行。完成后可关闭访问恢复仅本机，关闭访问不等于撤销授权。
   - 更改会更新当前用户的官方配置 `%APPDATA%\tap-code\server.env` 中的 `TAP_CODE_LISTEN`，由插件经单次确认的独立入口调用已核验的管理脚本先停再启，不依赖内核自身的 HTTP 重启任务或登录计划任务。会断开连接；发现重启可能结束会话则拒绝。确认时显示目标地址，执行中显示阶段和耗时，不需要点刷新。只关闭面板不会取消切换；应用期间不要停用插件或退出。失败时尽可能恢复原配置；若被中断、配置已被他人改动或服务没有恢复，请用官方工具核对监听范围、恢复仅本机并启动服务。
   - 跨网络或不支持管理的 Core：在「手机访问地址」输入指向同一内核、手机可达的 HTTPS 根地址（可信证书并支持 WebSocket），提交并确认。不要填回环地址。此地址只供手机连接，不会用于发送桌面令牌。
   - 在官方手机 App 选择「用配对码登录 → 扫描二维码」，也可输入地址和短码。桌面自动刷新，过期需重新配对。核对设备名及双方四位数字，一致才选 1、7 或 30 天并确认；不一致请拒绝。**设备获得内核访问权，并非单会话只读**。可在「已授权设备」撤销，不要分享二维码、短码或核对数字。
6. 停止插件、退出宿主不会终止独立 Core 的会话。在「内核管理」直接查看运行中和重启将结束的会话数量；没有风险标记也不保证能恢复。受管内核可直接重启，停止与回退位于「⋯」，停止后才提供卸载；执行前仍需确认。服务受 Windows Job 限制时请从资源管理器独立启动宿主，若宿主仍不允许独立服务则用官方工具。升级前请用官方工具做好备份。
7. 按需撤销手机。「内核管理 → ⋯」中的「清除本机连接与项目绑定」只删本机记录，Core 签发的令牌不会因此失效，桌面令牌要在官方工具内撤销。卸载默认保留插件数据；回退旧宿主前先移除不兼容插件。切换 Windows 用户需重新授权。

**兼容与回退**：原连接和绑定格式不变，旧的会话选择和供应商字段仅兼容保留。备份插件数据后可在插件管理中停止并回退至 0.7.0；没有可回退包时先卸载插件保留数据，再装旧版。回退插件不会自动更改内核版本。

## 本地构建和隔离检查

从仓库根目录运行，输出目录不能含同名包：

```powershell
python -B plugin-sdk/plugin.py check examples/plugins/tap-code
cargo test --locked --manifest-path examples/plugins/tap-code/Cargo.toml
# 可选：成品验收；仅在本机隔离目录使用已核验的测试 ZIP，勿指定生产目录
# TAP_QA_PIN 填独立核对过的 ZIP SHA-256；不要把来源不明的包当成已核验。
$env:TAP_QA_ARCHIVE = '<本机 ZIP 的绝对路径>'
$env:TAP_QA_PIN = '<可信的 SHA-256 小写十六进制>'
$env:TAP_QA_VERSION = '<自编译内核版本>'
$test = cargo test --locked --manifest-path examples/plugins/tap-code/Cargo.toml --no-run --message-format=json |
    ForEach-Object { $x = $_ | ConvertFrom-Json; if ($x.executable -and $x.profile.test) { $x.executable } } |
    Select-Object -Last 1
if (!$test) { throw "Missing test binary" }
# 可选：用同一可信程序和独立版本元数据验证暂存、模拟启动失败恢复、切换和回退。
$env:TAP_QA_SWITCH = '1'
& $test isolated_service_cycle --ignored --test-threads=1
$env:TAP_QA_SWITCH = $null
# 若环境明确报告 restartEnds=true，默认严格保活测试仍会失败。
# 可另设 $env:TAP_QA_VERIFY_GUARD='1' 后重跑，验证阻止误停、结束测试会话后的空闲重启与回退。
$env:TAP_QA_VERIFY_GUARD = $null
$env:TAP_QA_PIN = $null
$env:TAP_QA_VERSION = $null
# 可选：以可信 fork 的 debug EXE 与配套脚本在临时目录验证安装、升级、回切和篡改拒绝
$env:TAP_QA_FORK_ROOT = (Resolve-Path ../tapcode).Path
cargo test --locked --manifest-path examples/plugins/tap-code/Cargo.toml isolated_custom_release -- --ignored --test-threads=1
# 可选：给出官方 Windows x64 ZIP 的本地路径，在临时目录测试安装、卸载保留数据及升级
$env:TAP_QA_ARCHIVE = '<pre-0.0.4 ZIP>'
$env:TAP_QA_PREVIOUS = '<pre-0.0.3 ZIP>'
cargo test --locked --manifest-path examples/plugins/tap-code/Cargo.toml deployment::tests::isolated_ -- --ignored --test-threads=1
# 可选：仅在指定已核验的服务端文件后，单独运行隔离授权测试
$env:TAP_CODE_TEST_EXE = '<官方服务端EXE路径>'
cargo test --locked --manifest-path examples/plugins/tap-code/Cargo.toml isolated_core_login -- --ignored --test-threads=1
python -B plugin-sdk/plugin.py pack examples/plugins/tap-code --output target/tap-local
python -B -X utf8 examples/plugins/tap-code/smoke.py <官方服务端EXE路径> examples/plugins/tap-code/target/x86_64-pc-windows-msvc/release/tap-code-bridge.exe
# 可选：用配套开发版 Core、插件及桌面 Rust 测试程序做隔离往返；不传正式应用 EXE
cargo build --locked --manifest-path examples/plugins/tap-code/Cargo.toml
$reader = cargo test --locked --bin cli-manager --no-run --message-format=json |
    ForEach-Object { $x = $_ | ConvertFrom-Json; if ($x.executable -and $x.profile.test) { $x.executable } } |
    Select-Object -Last 1
if (!$reader) { throw "Missing test binary" }
python -B -X utf8 examples/plugins/tap-code/smoke.py ../tapcode/server/target/debug/tap-code-server.exe examples/plugins/tap-code/target/debug/tap-code-bridge.exe --desktop-test $reader
```

只用可信服务端文件。脚本复制单个 EXE、使用隔离目录和随机回环端口，创建临时令牌、测试项目和 CMD。验证内核管理面板、过期操作拒绝、重启影响、配对与撤权、目录登记和解除绑定。退出插件后，模拟手机用独立令牌读取历史并通过临时 Codex 替身续聊；指定配套 Core 和桌面测试程序时还会验证长日志和桌面回读。不会用真实账号启动 AI。实测边界见[验收记录](../../../verification.md)。
