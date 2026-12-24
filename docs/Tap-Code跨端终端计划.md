# Tap Code 跨端终端（方案 B+）

## 当前结论

**2026-12-24 用户认可方向，尚未实施。** 桌面只用 FarDock 的 GPUI；主程序补通用、按需授权的终端接口；独立插件适配 Tap Code Core；移动端复用官方 Android / iOS 客户端。不是再装一套 Windows 桌面端，不引入 Flutter 桌面运行时或 WebView，不自研手机 App。Web 客户端不在首版范围。

**进度：0/8。** 目前仅完成源码评估（FarDock `68ecb4a`、Tap Code `e26ecf6`），未运行内核、未验证手机。收到开工指令后，从第 1 轮隔离验证开始，不先改造本地 PTY。

**接续规则：** 每次开工、跨会话或上下文压缩后，先读本页和[终端约定](../.trellis/spec/backend/terminal-contracts.md)，对照 Git、现有实现和上一轮证据。每轮收尾在本页更新状态、实际验证、未通过项和下一步，详细记录链接到[验收报告](../verification.md)。核心验收未通过就记录阻塞，不能只凭编译、模拟消息或菜单出现标为完成。需要改变架构方向或放宽权限时先说明差异。

## 职责与不可混淆的行为

- **宿主**保留本地 PTY、GPUI 渲染、项目树、分屏、文件和 Git。把“工具类型”（如 Codex）与“运行方式”（本地或插件后端）分开。未装插件时不下载、不启动 Core，不把它的依赖编进主程序；普通终端行为不变。
- **插件**负责连接、版本协商、项目和 Profile 映射、流协议转换、配对与内核管理。专属协议只留在插件。设置、菜单、二维码、确认和进度复用宿主 GPUI，验收主题、中英、焦点、Esc、点外关闭和返回终端。沿用[插件协议](本地插件.md)和[SDK](../plugin-sdk/README.md)的兼容与信任规则。
- **独立 Core / Holder** 持有跨端会话。桌面经插件、手机直接连接同一 Core，手机不依赖 GPUI 转发。只对从创建时选择跨端后端的会话承诺接力；不把历史续聊、重启 CLI、截图或镜像冒充接管正在运行的本地 PTY。
- **生命周期**：区分断开标签、结束会话、退出宿主并保留后台、停止内核。区分插件自管、本机已有和远程内核；停用或卸载时明确提示自管任务和数据的处理方式，不擅停或卸载外部内核，不静默注册登录任务。插件进程照常回收，不放松普通插件的进程隔离。
- **授权**：按项目、会话和操作限定范围。插件后端不因此获得任意本地终端读写权；不导出供应商库、密钥或全局 Hook。优先映射内核 Profile，确保一个会话只有一方负责启动和审批。手机授权不能等同于单会话只读权限。默认仅回环，外部访问需明确授权、安全传输和可撤销设备凭据。

## 八轮计划与验收

| 轮次 | 交付与通过条件 | 状态 |
|---|---|---|
| 1 独立内核 | 隔离数据、端口和测试项目，不安装官方桌面端。核对版本、认证、创建真实 Shell、收发、调整尺寸、断开重连；用原进程和会话内状态证明没有重启，检查 Holder 是否实际启用、异常与清理。 | 未开始 |
| 2 宿主终端后端 | 分离渲染与本地进程；回归原有 Shell、Codex、分屏输入归属、中文输入、复制粘贴、链接、滚动、退出及恢复。 | 未开始 |
| 3 通用插件接口 | 独立示例插件在真实宿主中注册并打开交互终端；验证授权、撤销、流量过载、插件崩溃、旧插件兼容。 | 未开始 |
| 4 Tap Code 适配 | 从现有创建终端入口选后端，绑定项目和 Core，GPUI 实时操作；校验跨项目隔离、重连补发、断开与结束的区别。 | 未开始 |
| 5 移动接力 | 官方手机客户端真机扫码、双端核对、过期和撤销、只看与主动接管、取回控制、断网重连不重复输入。Android、iOS 分列结果。 | 未开始 |
| 6 业务融合 | 真实 Codex / Claude 核对供应商来源、Hook 去重、批准与拒绝、历史绑定；普通本地会话不受影响。 | 未开始 |
| 7 部署与生命周期 | 支持连接已有内核及选装自管内核，验证代理下载、可信校验、取消、版本不兼容、更新回退、退出后手机续用、卸载保留数据。 | 未开始 |
| 8 发布验收 | 用正式构建走完整桌面与手机链路；记录平台和版本、启动/编译耗时、包体、空闲与多会话资源、崩溃恢复、残留进程及未覆盖项。 | 未开始 |

## 接口草案与待验证风险

以下为候选名，不是已发布协议。按真实调用链逐项引入，不先建一整套空接口。

- 终端：`terminal.provider.v1`、`terminal.stream.v1`、`terminal.control.v1`、`terminal.lifecycle.v1`。控制与数据分开；现有单请求、64 KiB JSON-RPC 不直接承担持续输出。考虑有界队列、回放缺口、尺寸顺序、输入确认和单设备控制权。
- 业务：`workspace.projects.v1`、`agent.session.v1`、`agent.approvals.v1`、`provider.profiles.v1`。已有脱敏 Hook 事件不是审批通道。
- 服务：`credentials.v1`、`ui.qrcode.v1`、`network.download.v1`、`runtime.component.v1`、`ui.panel.v1`。首选轻量适配器与独立 Core，不把完整官方包塞进市场。自管数据优先放在宿主数据目录下，具体目录、可信分发和进程管理方案待验证。

**静态审查依据**（不是运行通过）：[独立构建](https://github.com/tapaixx/tapcode/blob/e26ecf6/.github/workflows/release-core.yml#L192-L220)、[无网页资源时的服务端](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/main.rs#L1274-L1349)、[Windows Job 降级](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/main.rs#L1375-L1398)与[宿主插件回收](../src/platform/windows/plugin_process.rs)、[会话重接](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/sessions.rs#L3999-L4020)、[移动端流协议](https://github.com/tapaixx/tapcode/blob/e26ecf6/app/lib/api/stream.dart)、[配对](https://github.com/tapaixx/tapcode/blob/e26ecf6/server/src/pairing.rs)。上游仍处预览期，联调需记录内核和客户端版本；再分发前复核 LICENSE、NOTICE 及第三方素材。
