# Design — 远程连接配置体验简化（V1.5.4）

> 本文档对齐并锁定 `#13`（前端审计）与 `#14`（后端审计）的跨层 IPC/DTO 契约、GitNexus 上游影响面、Rust 编排架构与前端组件拆分，消除任何跨层命名或类型分歧。

---

## 1. 跨层 IPC 与 DTO 契约（权威锁定）

### 1.1 新增 Tauri Commands（`src-tauri/src/commands/web_remote.rs`，注册于 `src-tauri/src/lib.rs`）

既有 `web_server_*` 与 `web_device_*` 命令签名 **100% 向后兼容**（继续服务「连接远程服务器」模式与既有调用方）。新增统一本机模式编排命令（均为 `async` + `tauri::async_runtime::spawn_blocking`，遵循 `web-service-contracts.md` L115）：

| Tauri Command | 前端包装 | 请求 DTO | 返回 DTO |
| --- | --- | --- | --- |
| `web_remote_enable_local` | `webServerApi.enableLocal(req)` | `EnableLocalWebRequest` | `LocalWebStatus` |
| `web_remote_disable_local` | `webServerApi.disableLocal()` | *(无参数)* | `LocalWebStatus` |

#### `EnableLocalWebRequest`（Rust `#[serde(rename_all = "camelCase")]` ↔ TS `src/shared/lib/webServer.ts`）
```ts
export interface EnableLocalWebRequest {
  bind: string;
  port: number;                         // u16, 1..=65535
  preferredInterface?: string | null;   // 具体非回环网卡名；回环 / 0.0.0.0 时传 null
  trustedNetwork: boolean;              // 非回环 HTTP 显式风险勾选
  allowedOrigin?: string | null;        // 自定义域名/反代或 0.0.0.0 时必填；具体网卡留空则自动推导
  autoStart: boolean;                   // 本机模式统一开机自启（同步至本机服务与本机设备 profile）
  adminUsername: string;                // 默认 "admin"
  adminPassword?: string | null;        // Option B: !configured 必填；configured 时空值表示保持不变
  deviceName?: string | null;           // 留空保留现有名称或回落主机名
  uploadWallpaper: boolean;             // 默认 true
}
```

#### `LocalWebStatus`（Rust `#[serde(rename_all = "camelCase")]` ↔ TS `src/shared/lib/webServer.ts`）
```ts
export interface LocalWebStatus {
  server: WebServerStatus;
  device: WebDeviceStatus;
}
```
> **前端状态源约定**：`webServerApi.enableLocal()` 与 `webServerApi.disableLocal()` 成功后，前端必须将 `result.device` 同步发布至 `webDeviceStatusSource`（遵循 `web-service-contracts.md` L163），确保全局设备连接状态快照与设置页即时一致且不破坏请求顺序保护。

### 1.2 `WebServerStatus` 增量字段（向后兼容，仅追加 camelCase 字段）

统一对齐前端与后端命名（不新增 `effectiveOrigin` 或 `bindInterfaceMissing`，有效浏览地址由前端沿用 `status.allowedOrigin || status.url`）：

| Rust 字段（`web_server.rs`） | JSON / TS 字段（`webServer.ts`） | 类型 | 语义 |
| --- | --- | --- | --- |
| `pub admin_username: String` | `adminUsername` | `string` | 当前已保存的管理员用户名（供表单初始化，不含密码） |
| `pub preferred_interface: Option<String>` | `preferredInterface` | `string \| null` | 已选具体非回环网卡名称（用于 DHCP IP 变更推荐匹配） |
| `pub bind_ip_missing: bool` | `bindIpMissing` | `boolean` | 已保存的 `bind` 为具体非回环 IP 且当前不在 `list_afinet_netifas()` 中 |
| `pub suggested_rebind_ip: Option<String>` | `suggestedRebindIp` | `string \| null` | `bindIpMissing=true` 时按同网卡名同地址族优先（跳过 `169.254.x.x` 链路本地地址）、否则首条私有 IPv4 推荐的新 IP |

### 1.3 Web 协议增量字段（`AuthStatusResponse`）

- **Rust**（`crates/web-protocol/src/lib.rs`）：`AuthStatusResponse` 新增 `#[serde(default)] pub trusted_network: bool`（序列化为 `trustedNetwork`）。
- **安全门禁**（`apps/server/src/api.rs`、`apps/server/src/mobile.rs`）：
  - `api::auth_status`：`trusted_network: user.is_some() && state.config.trusted_network`（**严禁向未登录请求暴露服务端网络配置**）。
  - `api::login` 与 `mobile::redeem`：`trusted_network: state.config.trusted_network`。
- **TS**（`src/shared/types/webBrowser.ts`）：`AuthStatus` 新增 `trustedNetwork?: boolean`；旧服务端省略时默认 `false`（退回仅 HTTPS 扫码）。

### 1.4 稳定错误码约定

| 后端错误码 | 触发时机 | 前端映射（`webNetworkGuidance.ts`） |
| --- | --- | --- |
| `"admin_password_required"` | Option B：首次未配置（`!configured`）且 `adminPassword` 为空/纯空白时，在写配置/写凭据/启服务之前直接拒绝 | `settings.webServer.errorPasswordRequired`（双语提示“首次开启服务请先设置管理员密码”） |
| 既有信任/Origin 错误 | 非回环 HTTP 未勾选信任、`0.0.0.0` 缺 Origin、Origin 非法 | 复用既有 `webNetworkErrorKey` 本地化映射 |

---

## 2. 合并 GitNexus 上游影响表（`--direction upstream`）

> 依据 `AGENTS.md`：编辑前完成全部拟改动符号的上游影响评估；对 `HIGH` 风险项明确保护策略，对 `UNKNOWN`/IPC-0 项均已通过跨语言文本检索核实全部调用点。

| 符号 | 所在文件 | GitNexus 风险 | 影响 / 直接调用 | 核实调用点与设计策略 |
| --- | --- | --- | --- | --- |
| `normalize_public_url` | `src-tauri/src/infrastructure/web/device_urls.rs` | **HIGH** | 14 / 4 | `new_profile`, `validate_profile`, `web_device_mobile_ticket`, `DaemonState::handle_request`。**决策：不修改**，完整保留 HTTPS/受信网络门禁。 |
| `WebDeviceProfile` | `src/shared/lib/webDevice.ts` & `src-tauri/src/commands/web_device.rs` | **MEDIUM** | 17 / 8 | TS 8 处 + Rust 内部。**决策：保持 Schema 零破坏**，不改字段结构。 |
| `WebServerStatus` | `src/shared/lib/webServer.ts` & `src-tauri/src/commands/web_server.rs` | LOW | 4 / 2 | `WebServerSettingsSection`, `WebDeviceSettingsSection`。仅追加 4 个增量字段。 |
| `web_server_save_config` / `start` / `stop` | `src-tauri/src/commands/web_server.rs` | LOW (IPC 0) | 0 / 0 | 文本核实：`webServer.ts:30-34`, `src-tauri/src/lib.rs:859-863`。签名保持 100% 兼容。 |
| `web_device_save_profile` / `mobile_ticket` / `create_pairing` | `src-tauri/src/commands/web_device.rs` | LOW (IPC 0) | 0 / 0 | 文本核实：`webDevice.ts:109-117`, `src-tauri/src/lib.rs:839-855`。签名保持 100% 兼容。 |
| `web_server::auto_start` / `web_device::auto_start` | `web_server.rs:631`, `web_device.rs:1591` | LOW | 3 / 1 | 唯一调用点：`src-tauri/src/lib.rs:529-537`（交换启动顺序）。 |
| `run_with_shutdown_ready` | `apps/server/src/lib.rs:127` | **UNKNOWN** | — | 文本核实全部 4 处：`apps/server/src/lib.rs`, `tests/reconnect.rs:30`, `web_server.rs:392`。签名不变，仅 `Config` 新增 `local_auto_pair: Option<LocalAutoPair>`（默认 `None`）。 |
| `configure_admin` | `apps/server/src/storage/admin_credentials.rs:8` | **UNKNOWN** | — | 文本核实：`apps/server/src/lib.rs:158`, `tests/auth_reliability.rs`, `tests/reconnect.rs:244`。不改签名。 |
| `auth_status` / `AuthStatusResponse` | `apps/server/src/api.rs:126`, `crates/web-protocol/src/lib.rs:134` | **UNKNOWN** | — | 文本核实：`apps/server/src/lib.rs:41`, `api.rs:131,188`, `mobile.rs:156`, `apps/web/src/webClient.ts:38`, `apps/web-tap/src/protocol.ts:16`。增量字段 wire 兼容。 |
| `RemoteConnectionsSettingsPage` | `src/features/settings/components/pages/RemoteConnectionsSettingsPage.tsx` | LOW | 1 / 1 | `SettingsModal.tsx:415`, `scripts/ccConnectRemoval.test.mjs:53`, `scripts/settingsEscape.browser.test.mjs:43`。 |
| `WebServerSettingsSection` / `WebDeviceSettingsSection` | `src/features/settings/components/` | LOW | 2 / 1 | `RemoteConnectionsSettingsPage.tsx`, `webNetworkSettings.test.mjs`, `ccConnectRemoval.test.mjs`, `webPairingLifecycle.test.mjs:20`。 |
| `WebMobileAccess` | `src/features/settings/components/WebMobileAccess.tsx` | LOW | 3 / 1 | `WebDeviceSettingsSection.tsx:261`（重构后同时复用于 `WebLocalReadyBar.tsx`）。 |
| `webNetworkGuidance` / `webSettingsDraft` | `src/features/settings/lib/` | LOW (reducer 0) | 3~9 / 2~4 | 文本核实：`WebServerSettingsSection`, `WebDeviceSettingsSection`, `webNetworkSettings.test.mjs`。 |
| `MobileQr` | `apps/web/src/BrowserAccess.tsx:9` | **UNKNOWN** | 0 / 0 | 文本核实唯一调用点：`apps/web/src/views.tsx:455`（`HostHome`）。 |

---

## 3. Rust 后端架构设计

### 3.1 本机自动配对钩子（`apps/server`）
- **`apps/server/src/config.rs`**：新增 `LocalAutoPair { device_id, machine_id, client_kind, name, platform, app_version, device_token_hash }`，在 `Config` 追加 `pub local_auto_pair: Option<LocalAutoPair>`（`from_env` / `from_sources` / 测试构造均默认 `None`，独立部署 `apps/server` 永不触发自动配对）。
- **`apps/server/src/storage.rs`**：新增 `Storage::ensure_local_device_paired(&self, pair: &LocalAutoPair) -> Result<(), AppError>`：
  - 在 `BEGIN IMMEDIATE` 事务中查询单管理员用户（`SELECT id FROM users ORDER BY created_at LIMIT 2`，非唯一用户报错）。
  - 查询 `devices WHERE id = ?1`：
    1. 已绑定该管理员且 `device_token_hash` 一致：纯 no-op（保留 `paired_at`、`workspace_snapshot_json`、壁纸、历史与既有手机 `browser_sessions`）。
    2. 行已存在但 `user_id` 或 `device_token_hash` 不一致：`UPDATE` 更新归属、令牌哈希及 `COALESCE` 元数据。
    3. 行不存在：`INSERT` 初始离线设备记录（`status = 'offline'`, `capabilities_json = '[]'`）。
- **`apps/server/src/lib.rs`**：在 `run_with_shutdown_ready` 中紧随 `storage.configure_admin(...)`（L164）之后、在 `storage.mark_all_devices_offline()`（L165）之前，若 `config.local_auto_pair` 为 `Some(ref pair)` 则调用 `storage.ensure_local_device_paired(pair)`，复用同一 SQLite 连接池避免额外锁竞争。

### 3.2 统一本机启停编排（`src-tauri/src/commands/web_remote.rs`）
1. **`web_remote_enable_local`**（全程持有 `WebServerManager.lifecycle` 锁序列化）：
   - **Option B 前置校验**：检查 `web_server::credential_exists()?`；若 `!configured` 且 `admin_password` 去除空白后为空，直接返回 `Err("admin_password_required")`，零副作用。
   - **设备身份与令牌准备**：加载当前渠道既有 `WebDeviceProfile`（保留 `web-device.dev.json` 与 `web-device.json` 各自独立 `client_id`）或生成新 `client_id` + `machine_id`。读取 keyring `web-device-token:<client_id>`：若已存在非空令牌则**复用**（避免本机/远程切换破坏已配对远程令牌）；否则使用 `cli_manager_web_server::auth::random_token()` 铸造 32 字节随机令牌写入 keyring，并标记 `minted_device_token = true`。
   - **服务保存、启动与原子回滚**：记录旧 `web-server.json`、旧密码与 `was_server_running`；写入新配置（含 `preferred_interface`）及可选新密码 -> 若运行中则先停止 -> 携带 `local_auto_pair: Some(...)` 启动并等待 `ready_rx` 就绪。
     - **失败回滚**：恢复旧 `web-server.json` 与旧管理员密码；仅当 `minted_device_token == true` 时删除新铸造的设备令牌；若 `was_server_running` 则重启原监听。
   - **设备配置同步与即时连接**：服务就绪后调用 `web_device_save_profile_blocking` 写入：
     - `server_url` = `server_status.local_device_url`（`ws://127.0.0.1:<port>/ws/device` 或 `[::1]`）
     - `public_access_url` = 若 `server_status.network_exposed || server_status.allowed_origin.is_some()` 则取 `server_status.url`，否则 `""`
     - `trusted_network` = `server_status.trusted_network`
     - `name` = `request.device_name` 非空值 || 既有 `name` || 主机名 || `"Desktop"`
     - `auto_start` = `server_status.auto_start`
     - `upload_wallpaper` = `request.upload_wallpaper`
     随后调用 `web_device_restart_blocking`，触发本地 `WebDeviceManager` / `cli-manager-web-daemon` 立即连接回环 WS 并收到 `HelloOk { paired: true }`。
2. **`web_remote_disable_local`**（持有 `WebServerManager.lifecycle` 锁）：
   - 读取已保存 `WebDeviceProfile`；仅当 `is_loopback_device_url(&profile.server_url)` 为真时停止 `web_device`（**绝不断开或改动指向独立远程服务器的配置**）。
   - 调用 `web_server::stop_locked` 停止嵌入式服务并返回最新 `LocalWebStatus`。
3. **DHCP 网卡缺失检测与事件推送（`src-tauri/src/commands/web_server.rs`）**：
   - `WebServerConfig` 追加 `#[serde(default)] pub preferred_interface: Option<String>`（具体非回环网卡保存时写入，回环/`0.0.0.0` 清为 `None`）。
   - `web_server::status()` 不调用 `validate_config()`，直接比对 `list_afinet_netifas()` 计算 `bind_ip_missing` 与 `suggested_rebind_ip`（优先匹配 `preferred_interface` 同地址族且排除 `169.254.x.x` 链路本地地址，次选首条私有 IPv4）。
   - 在 `start`/`stop`/`save` 状态切换点显式发射 `"web-server-status-changed"` 事件，消除 2 秒轮询延迟。
4. **冷启动顺序与自愈（`src-tauri/src/lib.rs:527-538`）**：
   - 调整启动顺序：`commands::web_server::auto_start` **先于** `commands::web_device::auto_start` 执行，消除本机模式冷启动 `os error 10061` 与 3 秒退避卡顿。
   - `web_server::auto_start` 若检测到已存在回环 `WebDeviceProfile` 且 keyring 存在设备令牌，自动传入 `LocalAutoPair`（若用户重建 `web-server.db` 可无感自愈）。

---

## 4. 前端与 Web UI 架构设计

> 严格遵循 `AGENTS.md`（单文件 `< 2000` 行，目标组件 `< 350` 行）与 `.trellis/spec/frontend/settings-visual-contracts.md`（Linear/Raycast 表面令牌、左对齐流式布局、`<760px` 紧凑适配、`zh-CN`/`en-US` 双语同步、`<Collapse keepMounted={false}>` 保持 `Tab` 与 `Esc` 行为正确）。

### 4.1 组件与模块拆分

| 文件 | 角色 | 预估行数 | 关键职责 |
| --- | --- | --- | --- |
| `src/features/settings/components/pages/RemoteConnectionsSettingsPage.tsx` | 顶层模式切换页 | ~95 | 顶部 `SegmentedControl`（`local` 本机 Web 服务 / `remote` 连接远程服务器）；首次加载且用户未手动点选时，若 `!serverStatus.running && isRemoteServerUrl(deviceStatus.profile?.serverUrl)` 自动切到 `remote`；后台轮询绝不覆写手动切换。按模式渲染 `WebServerSettingsSection` 或 `WebDeviceSettingsSection`。 |
| `src/features/settings/components/WebServerSettingsSection.tsx` | 统一本机模式容器 | ~260 | 消费 `webServerApi`（2s 轮询 + 事件）与 `webDeviceStatusSource`（零新增轮询）。顶部单主按钮（停止→「开启 Web 服务」；运行干净→「停止服务」；运行有修改→「保存并重启」+ 次要「停止服务」+「还原更改」）；装配就绪操作栏、访问范围、Option B 管理员安全区、统一折叠「高级设置」。 |
| `src/features/settings/components/WebLocalReadyBar.tsx` *(新增)* | 运行就绪操作栏 | ~100 | `status.running` 时渲染 `.settings-subpanel`：有效浏览地址（`status.allowedOrigin \|\| status.url`）、「在浏览器打开」（`@tauri-apps/plugin-opener` `openUrl`）、「复制地址」、本机桥接状态胶囊，以及内联 `<WebMobileAccess />` 即时手机二维码。 |
| `src/features/settings/components/WebLocalAccessScope.tsx` *(新增)* | 三合一访问范围 + DHCP 横幅 | ~135 | 3 预设 `SegmentedControl`（`loopback` 仅本机 / `lan` 局域网或虚拟组网 / `domain` 自定义域名与 HTTPS 反代）；`lan` 展示网卡选择、推导 URL 预览与**单一显式风险勾选框**（含 `ShieldAlert` 风险说明，绝不静默默认开启）；当 `status.bindIpMissing` 为真时展示 `.settings-callout[data-tone="warning"]` 与一键重绑 `suggestedRebindIp` 按钮。 |
| `src/features/settings/components/WebDeviceSettingsSection.tsx` | 精简远程服务器模式 | ~220 | 仅面向独立远程服务器，移除「使用本机服务地址」按钮；保留 `serverUrl`、`publicAccessUrl`、`deviceName`、`autoStart`、折叠高级区（`webTerminalBatchKiB`、独立 `trustedNetwork`、`uploadWallpaper`）、配对码（保留 `pairingRefreshDelay` 计时器兼容 `webPairingLifecycle.test.mjs`）、`<WebMobileAccess />` 与重置设备；增加脏状态感知的「保存并连接 / 保存并重连」。 |
| `src/features/settings/components/WebMobileAccess.tsx` | 共享手机扫码组件 | ~55 | 保持严格可达性门禁（`https:/wss:` 或 `trustedNetwork && http:/ws:`，永不允许回环）；支持由 Local Mode 传入 `effectiveUrl` 与明确回环引导提示。 |
| `src/features/settings/lib/webSettingsDraft.ts` | 草稿状态机 | ~60 | 新增 `dirty: boolean` 与 `{ type: "reset" }` 动作，完整向后兼容既有修订号保护与单元测试。 |
| `src/features/settings/lib/webRemoteMode.ts` *(新增)* | 纯逻辑辅助模块 | ~110 | 可在 Node 单测直接覆盖的纯函数：`isRemoteServerUrl`、`detectInitialRemoteMode`、`deriveAccessScope`、`detectMissingNicBind`。 |
| `src/features/settings/lib/webNetworkGuidance.ts` | 网络引导与错误映射 | ~75 | 新增 `"admin_password_required"` -> `settings.webServer.errorPasswordRequired` 等错误映射。 |
| `src/shared/lib/webServer.ts` | 桌面服务端 IPC 封装 | ~90 | 扩展 `WebServerStatus` 增量字段、新增 `EnableLocalWebRequest`/`LocalWebStatus` 及 `enableLocal`/`disableLocal` 封装（并同步推送 `device` 至 `webDeviceStatusSource`）。 |

### 4.2 Option B 管理员密码 UX
- `!status?.configured`：在主流程默认展开展示，用户名默认 `admin`，密码框为必填，占位符使用新增键 `settings.webServer.passwordFirstTimePlaceholder`（中文“请设置管理员密码（首次启动必填）”，英文“Set an administrator password (required for first start)”）；为空时给出清晰行内提示或禁用/拦截提交。
- `status?.configured`：折叠于 `.settings-disclosure-trigger`（“修改管理员账号 / 密码”）内，密码框占位符沿用“留空表示保持不变”。

### 4.3 Web 端 `apps/web/src/BrowserAccess.tsx` 局域网 HTTP 扫码对齐
- `src/shared/types/webBrowser.ts`：`AuthStatus` 新增 `trustedNetwork?: boolean`。
- 将 `auth.trustedNetwork` 沿 `apps/web/src/useAppModel.ts` → `apps/web/src/App.tsx` → `apps/web/src/views.tsx`（`HostHome`）传入 `apps/web/src/BrowserAccess.tsx`（`MobileQr`）。
- `MobileQr` 判定逻辑升级为：
  `const protocolAllowed = location.protocol === "https:" || (Boolean(trustedNetwork) && location.protocol === "http:");`
  同时继续要求 `!isLoopback`。
- 同步更新 `apps/web/src/i18n.ts`（`zh` 与 `en`）中的 `mobileLoopback` 提示文案。

### 4.4 国际化同步范围
- `src/shared/i18n/messages/settings.zh-CN.ts` 与 `src/shared/i18n/messages/settings.en-US.ts`：覆盖模式切换、单主按钮各状态文案、就绪操作栏、访问范围三预设与风险勾选文案、DHCP 一键修复横幅、Option B 首次密码占位符与错误提示、高级设置统一开关、精简远程模式操作文案。
- `apps/web/src/i18n.ts`：覆盖 `zh` 与 `en` 的扫码可达性说明。
