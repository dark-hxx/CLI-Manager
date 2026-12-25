# Tap Code 跨端终端（方案 B+）

## 当前结论

**Core 仓库（2026-12-25 用户确认）**：Tap Code 内核在独立仓库开发，后续获准推送时使用个人 fork [GAMPA228/tapcode](https://github.com/GAMPA228/tapcode)（`origin`），[tapaixx/tapcode](https://github.com/tapaixx/tapcode)（`upstream`）只作上游参照。与 FarDock 宿主和插件的推送目标区分；不代表已发布或已切换安装来源。

**解耦第 2 轮（2026-12-25，Windows 源码，未发布）**：插件负责启停、重启、网卡切换、校验与失败回退。宿主只在逐次确认后调用同一已核验包的[独立服务入口](../plugin-sdk/README.md#确认式项目交换与受管组件)，不为启停识别 Core 版本、路径或脚本。临时计划任务会让 Core 禁用会话保管，未采用。隔离官方 656 验证工作进程退出后内核存活、重启续接原会话、占用端口时恢复原配置与服务；未切换真实网卡或实测手机。[验证与限制](../verification.md#tap-code-独立插件)。下一轮整理通用 SDK，再处理供应商授权和最终回归；本轮不改变供应商继承或密钥信任边界。

**解耦第 1 轮（2026-12-25，源码已实现，未发布）**：安装决策归插件。Tap Code 插件管理版本目录、发布源与散列，处理安装、停服升级、切换失败回退与保留数据卸载。为保留代理且不交付代理密码，提前实现最小 [GitHub 发布文件传输](../plugin-sdk/README.md#确认式项目交换与受管组件)。宿主不再下载指定版本或部署 Core；官方 pre-0.0.4 仍是本轮插件核验目标。当时规划后续依次处理服务生命周期、通用 SDK、供应商授权、清理回归；动态继承供应商不在本轮。[验证](../verification.md#tap-code-独立插件)

**2026-12-24 用户认可方向，通用接口已开始实施。** 桌面只用 FarDock 的 GPUI；主程序补通用、按需授权的终端接口；独立插件适配 Tap Code Core；移动端复用官方 Android / iOS 客户端。不是再装一套 Windows 桌面端，不引入 Flutter 桌面运行时或 WebView，不自研手机 App。Web 客户端不在首版范围。

**2026-12-24 进展**：用户要求第 2、3 轮先行，随后推进其余部分。现有 Core 路线已接入[独立 Windows 插件](../examples/plugins/tap-code/README.md)，[隔离验收](../verification.md#tap-code-独立插件)覆盖真实 CMD、会话接力及配对协议。用户已安装 Core，已下载官方桌面端和移动端；未访问真实凭据、改配置、接入已有会话或开放外网端口。官方桌面端只作对照，不是运行依赖。

**0.1.1 连接改版（历史）**：宿主区分常用命令、终端下拉及管理详情，不识别具体插件 ID。独立插件按 Windows 当前用户的受管安装记录、进程、镜像和实际监听发现 Core。仅已核验版本经二次确认可创建 7 天桌面授权；未识别版本及远程服务保留手动流程。手机入口独立，需要用户提供手机可达的同一 Core HTTPS 地址；不自动改变监听或提供公网访问。详见[操作步骤](../examples/plugins/tap-code/README.md)。

**0.2.0 手机配对**：GPUI 与 SDK 新增通用动态面板。插件支持已核验 Windows 受管实例的单网卡访问、重启风险检查、重启后校验和失败恢复，另支持手填 HTTPS。仅在明确确认后更改监听，局域网 HTTP 明文风险及关闭方法见[插件说明](../examples/plugins/tap-code/README.md)。已在隔离环境验证协议、模拟手机与控件；下一步用测试机验证真实监听切换和 Android / iOS 扫码，不以模拟结果替代。官方 Windows 参照 [LAN 页面](https://github.com/tapaixx/tapcode/blob/85b9c6c025aec001721b8183e96c70c6f9f150d3/app/lib/pages/settings/lan_page.dart) 和 [服务重启](https://github.com/tapaixx/tapcode/blob/85b9c6c025aec001721b8183e96c70c6f9f150d3/server/src/update.rs#L4155)。

**0.3.0 · P0（2026-12-25）**：本机受管 Windows 版先由插件复核身份、监听、运行会话，释放部署锁，再由宿主按固定白名单调用官方管理脚本。重启以实例更替、地址、身份及运行会话为准，不以接口接受请求为准。Core 656 [仅在没有 Holder 时标记 restartEnds](https://github.com/tapaixx/tapcode/blob/85b9c6c025aec001721b8183e96c70c6f9f150d3/server/src/sessions.rs#L5461)。已验证隔离服务重启与 Shell 变量保留、目录登记、按项目和工具映射 Profile、原生历史恢复和运行中复用。待验实际 GPUI 操作、网卡切换、真实账号和手机；本轮不打宿主包。

**1.5.5 / 0.4.0 · P1（2026-12-25）**：原生控制面板按内核、项目、供应商、会话与历史、手机配对、网络、设备分区，宽窗两列、窄窗一列。Windows 默认受管版支持确认后安装、检查版本、停服升级和保留数据卸载；不随插件装卸。映射已有 Profile 不复制密钥；新增独立的单项导入，遵循[供应商授权边界](../.trellis/spec/backend/terminal-contracts.md)。隔离构建、脚本启停、模拟手机、合成凭据与实窗布局见[验收报告](../verification.md#tap-code-独立插件)。下一步用测试账号和手机检查 API 请求、Hook 和实际网卡切换。

**1.5.6 / 0.4.1（2026-12-25）**：已将连接与重启影响、选择、分页、同步和错误反馈移回原控制面板；用户核对项目目录和授权设备访问范围后直接登记并绑定，冲突跳过。新版需宿主支持 inline 面板。隔离 Core、宿主及实窗验证范围见[验收报告](../verification.md#tap-code-独立插件)。真实手机、网卡切换与账号仍待验。

**1.5.7 / 0.5.0（2026-12-25）**：批量同步范围改为宿主勾选的本地项目。导入与选用分开，已核验本机受管 Core 可在无项目时按工具导入，逐项授权，失败时停止。已绑定项目直接选用 Core 配置，不影响本地供应商或当前会话；旧映射保留检查。见[验收报告](../verification.md#tap-code-独立插件)，手机、真实账号和网卡切换仍待验。

**接续规则：** 每次开工、跨会话或上下文压缩后，先读本页和[终端约定](../.trellis/spec/backend/terminal-contracts.md)，对照 Git、现有实现和上一轮证据。每轮收尾在本页更新状态、实际验证、未通过项和下一步，详细记录链接到[验收报告](../verification.md)。核心验收未通过就记录阻塞，不能只凭编译、模拟消息或菜单出现标为完成。需要改变架构方向或放宽权限时先说明差异。

## 职责与不可混淆的行为

- **宿主**保留本地 PTY、GPUI 渲染、项目树、分屏、文件和 Git。把“工具类型”（如 Codex）与“运行方式”（本地或插件后端）分开。未装插件时不下载、不启动 Core，不把它的依赖编进主程序；普通终端行为不变。
- **插件**负责连接、版本协商、项目和 Profile 映射、流协议转换、配对与内核管理。专属协议只留在插件。设置、菜单、二维码、确认和进度复用宿主 GPUI，验收主题、中英、焦点、Esc、点外关闭和返回终端。沿用[插件协议](本地插件.md)和[SDK](../plugin-sdk/README.md)的兼容与信任规则。
- **独立 Core / Holder** 持有跨端会话。桌面经插件、手机直接连接同一 Core，手机不依赖 GPUI 转发。只对从创建时选择跨端后端的会话承诺接力；不把历史续聊、重启 CLI、截图或镜像冒充接管正在运行的本地 PTY。
- **生命周期**：区分断开标签、结束会话、退出宿主并保留后台、停止内核。区分插件自管、本机已有和远程内核；停用或卸载时明确提示自管任务和数据的处理方式，不擅停或卸载外部内核，不静默注册登录任务。插件进程照常回收，不放松普通插件的进程隔离。
- **授权**：按项目、会话和操作限定范围。插件后端不因此获得任意本地终端读写权；不向插件导出供应商库、密钥或全局 Hook。优先映射内核 Profile，确保一个会话只有一方负责启动和审批。手机授权不能等同于单会话只读权限。默认仅回环，外部访问需明确授权、安全传输和可撤销设备凭据。

## 八轮计划与验收

| 轮次 | 交付与通过条件 | 状态 |
|---|---|---|
| 1 独立内核 | 隔离数据、端口和测试项目，不安装官方桌面端。核对版本、认证、创建真实 Shell、收发、调整尺寸、断开重连；用原进程和会话内状态证明没有重启，检查 Holder 是否实际启用、异常与清理。 | Windows Core 656 实测通过；隔离 Job 未启用 Holder，不能推断用户原服务状态 |
| 2 宿主终端后端 | 分离渲染与本地进程；回归原有 Shell、Codex、分屏输入归属、中文输入、复制粘贴、链接、滚动、退出及恢复。 | 已实现，Windows 自动回归通过；真实 Codex、系统 IME 和剪贴板等仍需手动回归 |
| 3 通用插件接口 | 独立示例插件在真实宿主中注册并打开交互终端；验证授权、撤销、流量过载、插件崩溃、旧插件兼容。 | Windows v1 已实现并联调；非真实跨端服务 |
| 4 Tap Code 适配 | 从现有创建终端入口选后端，绑定项目和 Core，GPUI 实时操作；校验跨项目隔离、重连补发、断开与结束的区别。 | Windows Shell 通过；按宿主网格回放，未按远端每次历史尺寸重排 |
| 5 移动接力 | 官方手机客户端真机扫码、双端核对、过期和撤销、只看与主动接管、取回控制、断网重连不重复输入。Android、iOS 分列结果。 | 真实 Core + 模拟手机授权及撤销、双连接控制和断网丢 ACK 通过。Android 未验，iOS 未验，过期未实等 |
| 6 业务融合 | 真实 Codex / Claude 核对供应商来源、Hook 去重、批准与拒绝、历史绑定；普通本地会话不受影响。 | 已接 Core Profile 逐项导入与映射、历史双 ID、简单 Hook 单次审批。真实账号、CLI 启动与审批闭环未验，复杂提示回原终端 |
| 7 部署与生命周期 | 支持连接已有内核及选装自管内核，验证代理下载、可信校验、取消、版本不兼容、更新回退、退出后手机续用、卸载保留数据。 | 已有内核：本机发现、确认授权、协议检查、DPAPI、受管版启停、重启及保活、退出连接。插件通过宿主受限传输获取官方受管包，按插件固定散列核验并部署，升级切换失败回退，卸载保留配置和数据。未做任意版本切换、取消下载或常驻监管，不放宽插件 Job 限制 |
| 8 发布验收 | 用正式构建走完整桌面与手机链路；记录平台和版本、启动/编译耗时、包体、空闲与多会话资源、崩溃恢复、残留进程及未覆盖项。 | Windows release 插件与隔离 GPUI 开发版通过部分验收；不是正式发行，真机、外部 TLS、崩溃恢复待验 |

## 接口草案与待验证风险

已落地[通用终端后端](../plugin-sdk/README.md#通用终端后端)、`ui.panel.v1`（含二维码、确认、一次性单行粘贴）和 `workspace.binding.v1`（只交付项目编号）。0.3.0 另有按操作确认的 `workspace.projects.v1` 和限受审组件的 `runtime.component.v1`（开发版已停用旧执行路径，改用 `runtime.component.v2`）。0.4.0 增加原生卡片布局 `ui.panel.dashboard.v1` 和宿主代办的 `provider.import.v1`。下方其余名字仍是候选。

- 终端：`terminal.provider.v1` 统一协商本轮必需的字节流、只读控制与生命周期，不再为不可单独使用的部分声明三个独立能力。逐次确认后新建独立通道，不复用单请求 JSON-RPC。入口有插件命令、当前项目右键和新建终端菜单。远端回放、输入回执与控制仲裁由插件和 Core 负责。
- 业务：`agent.session.v1`、`agent.approvals.v1`、`provider.profiles.v1`。已有脱敏 Hook 事件不是审批通道。
- 服务：`credentials.v1`、`ui.qrcode.v1`、`network.download.v1`。首选轻量适配器与独立 Core，不把完整官方包塞进市场。Windows 官方受管实例沿用其 AppData 目录；FarDock 插件自己的连接数据仍在宿主数据目录中。

**静态审查依据**（不是运行通过）：[独立构建](https://github.com/tapaixx/tapcode/blob/e26ecf6/.github/workflows/release-core.yml#L192-L220)、[无网页资源时的服务端](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/main.rs#L1274-L1349)、[Windows Job 降级](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/main.rs#L1375-L1398)与[宿主插件回收](../src/platform/windows/plugin_process.rs)、[会话重接](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/sessions.rs#L3999-L4020)、[移动端流协议](https://github.com/tapaixx/tapcode/blob/e26ecf6/app/lib/api/stream.dart)、[配对](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/pairing.rs)。上游仍处预览期，联调需记录内核和客户端版本；再分发前复核 LICENSE、NOTICE 及第三方素材。
