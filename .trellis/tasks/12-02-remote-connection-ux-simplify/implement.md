# Implementation Plan — 远程连接配置体验简化（V1.5.4）

> 按无文件冲突的并行工作流拆分，严格遵循 `AGENTS.md`（单文件 `< 2000` 行、定向测试、交付前跨层验证与 `V1.5.4` 变更记录）。

---

## Workstream 1：Rust 后端与 Web 协议（可与 Workstream 2 并行）

**负责范围（独占文件清单）**：
1. `crates/web-protocol/src/lib.rs`
   - `AuthStatusResponse` 新增 `#[serde(default)] pub trusted_network: bool`。
2. `apps/server/src/config.rs`
   - 新增 `LocalAutoPair` 结构体与 `Config.local_auto_pair: Option<LocalAutoPair>`（默认 `None`）。
3. `apps/server/src/storage.rs`
   - 实现 `Storage::ensure_local_device_paired(&self, pair: &LocalAutoPair)`（`BEGIN IMMEDIATE` 事务、幂等、按 `client_id` 隔离 Dev/Release）。
4. `apps/server/src/lib.rs`
   - 在 `run_with_shutdown_ready` 中紧随 `configure_admin` 后调用 `ensure_local_device_paired`（仅当 `config.local_auto_pair` 为 `Some`）。
5. `apps/server/src/api.rs` & `apps/server/src/mobile.rs`
   - `api::auth_status` 仅在 `user.is_some()` 时返回 `state.config.trusted_network`；`api::login` 与 `mobile::redeem` 返回 `state.config.trusted_network`。
6. `apps/server/tests/auth_reliability.rs`（或新增聚焦测试）
   - 补齐 3 项服务端测试：`ensure_local_device_paired_creates_and_is_idempotent`、`ensure_local_device_paired_isolates_dev_and_release_client_ids`、`auth_status_exposes_trusted_network_only_when_authenticated`。
7. `src-tauri/src/commands/web_server.rs`
   - `WebServerConfig` 新增 `preferred_interface: Option<String>`；`WebServerStatus` 新增 `admin_username`、`preferred_interface`、`bind_ip_missing`、`suggested_rebind_ip`；`status()` 实现 DHCP 缺失检测与推荐 IP 计算（跳过 `169.254.x.x`）；在 `start`/`stop`/`save` 发射 `"web-server-status-changed"`；为 `web_remote` 暴露内部加锁辅助与 `auto_start` 自愈 `LocalAutoPair`。
   - 补齐 `bind_ip_missing_and_suggested_rebind_ip` 单元测试。
8. `src-tauri/src/commands/web_remote.rs` *(新增)*
   - 实现 `EnableLocalWebRequest`、`LocalWebStatus`、`web_remote_enable_local`（Option B `"admin_password_required"` 校验、令牌复用/铸造、启动失败原子回滚、设备同步与重启）与 `web_remote_disable_local`（`is_loopback_device_url` 仅断开本机回环设备）。
   - 补齐 Option B 密码校验、远程 `wss://` 保护、启动失败回滚单元测试。
9. `src-tauri/src/commands/mod.rs` & `src-tauri/src/lib.rs`
   - 导出并注册 `web_remote_enable_local`、`web_remote_disable_local`；交换 `src-tauri/src/lib.rs:527-538` 启动顺序为 `web_server::auto_start` 先于 `web_device::auto_start`。

**明确不修改**：`src-tauri/src/infrastructure/web/device_urls.rs`（`normalize_public_url` 高风险门禁保持不变）、`WebDeviceProfile` 既有持久化字段结构。

---

## Workstream 2：桌面设置页前端、Web UI 与双语词典（可与 Workstream 1 并行）

**负责范围（独占文件清单）**：
1. `src/shared/lib/webServer.ts`
   - 扩展 `WebServerStatus`（`adminUsername`, `preferredInterface`, `bindIpMissing`, `suggestedRebindIp`）；新增 `EnableLocalWebRequest`、`LocalWebStatus` 及 `enableLocal()`、`disableLocal()` 包装（回写 `result.device` 到 `webDeviceStatusSource`）。
2. `src/shared/types/webBrowser.ts`
   - `AuthStatus` 新增 `trustedNetwork?: boolean`。
3. `src/features/settings/lib/webSettingsDraft.ts`
   - 新增 `dirty: boolean` 与 `{ type: "reset" }`，向后兼容现有 reducer 契约。
4. `src/features/settings/lib/webRemoteMode.ts` *(新增)*
   - 实现 `isRemoteServerUrl`、`detectInitialRemoteMode`、`deriveAccessScope`、`detectMissingNicBind`。
5. `src/features/settings/lib/webNetworkGuidance.ts`
   - 新增 `"admin_password_required"` 等错误本地化键映射。
6. `src/features/settings/components/WebLocalReadyBar.tsx` *(新增)*
   - 运行就绪操作栏：有效地址、`openUrl` 打开浏览器、复制地址、本机桥接状态与内联 `<WebMobileAccess />`。
7. `src/features/settings/components/WebLocalAccessScope.tsx` *(新增)*
   - 访问范围三合一（`loopback` / `lan` / `domain`）、单一显式局域网风险勾选框、DHCP IP 缺失警告与一键重绑按钮。
8. `src/features/settings/components/WebMobileAccess.tsx`
   - 保持严格可达性门禁，支持传入 `effectiveUrl` 并优化回环状态提示。
9. `src/features/settings/components/WebServerSettingsSection.tsx`
   - 重构为统一本机模式容器（单主按钮 CTA、就绪栏、访问范围、Option B 首次/已配置密码区、统一折叠高级设置）。
10. `src/features/settings/components/WebDeviceSettingsSection.tsx`
    - 精简为远程服务器模式卡片（移除 `useLocalServer`、保留 `pairingRefreshDelay` 与独立远程信任开关、增加脏感知保存并连接/重连）。
11. `src/features/settings/components/pages/RemoteConnectionsSettingsPage.tsx`
    - 顶层 `SegmentedControl` 模式切换 + 首次自动探测远程模式（不覆写手动切换）。
12. `src/shared/i18n/messages/settings.zh-CN.ts` & `src/shared/i18n/messages/settings.en-US.ts`
    - 同步新增与更新全部中英文文案。
13. `apps/web/src/useAppModel.ts`、`apps/web/src/App.tsx`、`apps/web/src/views.tsx`、`apps/web/src/BrowserAccess.tsx`、`apps/web/src/i18n.ts`
    - 透传 `auth.trustedNetwork` 至 `MobileQr`，对齐受信任非回环 HTTP 扫码能力并更新中英文提示。
14. 前端测试更新与新增：
    - `src/features/settings/lib/webNetworkSettings.test.mjs`（覆盖 `webRemoteMode`、`dirty`/`reset`、单主按钮、Option B、DHCP 建议、受信任勾选与远程模式独立性）。
    - `scripts/ccConnectRemoval.test.mjs`（如断言同时渲染两卡，对齐模式切换后的行为验证并保持零 cc-connect 校验）。
    - 新增 `apps/web/src/browserAccess.test.mjs`（或对应既有测试目录）覆盖 `MobileQr` 的 `https:` / `trustedNetwork && http:` / 回环拒绝逻辑。

---

## Workstream 3：契约规范与 V1.5.4 交付文档（Workstream 1 & 2 完成后执行）

**负责范围（独占文件清单）**：
1. `.trellis/spec/backend/web-service-contracts.md`
   - 更新 **L56–71**（新增 `web_remote_enable_local` / `web_remote_disable_local`、`WebServerStatus` 增量字段、`AuthStatusResponse.trustedNetwork` 仅认证可见）、**L121**（本机模式单一显式同意与远程模式独立同意边界）、**L142–150**（本机自动配对幂等与回滚契约）、**L165–167**（冷启动顺序与回环联动停止）、**L209–210**（Web `BrowserAccess` 局域网 HTTP 扫码对齐）、**L422–427**（就绪顺序与回滚边界）。
2. `docs/web-network-access.md`
   - 更新 **L1–14**（局域网 / Tailscale / NetBird 简化操作步骤）与 **L38**（Nginx 反代本机模式下二维码自动复用公网 HTTPS Origin）。
3. `CHANGELOG.md`
   - 按现有格式写入 `[V1.5.4]` 远程连接配置体验简化与 Web 扫码对齐变更条目。
4. `docs/功能清单.md`
   - 在远程连接 / Web 服务对应板块准确记录本次新增、优化与修复内容。

---

## Workstream 4：分层验证与交付门禁

### 4.1 后端与协议验证
```powershell
cargo test --manifest-path crates/web-protocol/Cargo.toml
cargo fmt --manifest-path apps/server/Cargo.toml --check
cargo check --manifest-path apps/server/Cargo.toml
cargo test --manifest-path apps/server/Cargo.toml
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml web_server
cargo test --manifest-path src-tauri/Cargo.toml web_device
cargo test --manifest-path src-tauri/Cargo.toml web_remote
```

### 4.2 前端、Web UI 与架构门禁
```powershell
npx tsc --noEmit
npm run web:typecheck
npm run tap:typecheck
node --test src/features/settings/lib/webNetworkSettings.test.mjs src/shared/lib/webDeviceStatus.test.mjs scripts/ccConnectRemoval.test.mjs scripts/webPairingLifecycle.test.mjs scripts/settingsPresentation.test.mjs scripts/settingsFocus.test.mjs scripts/settingsDialog.test.mjs
npm run build
npm run web:build
npm run check:architecture -- --strict
```

### 4.3 GitNexus 变更影响复核（提交前必跑）
```powershell
node .gitnexus/run.cjs detect-changes --scope all --repo .
```
> 若返回 `partial: true` 或 `truncated: true` 不可当作通过，需重跑或补齐源码/diff 核对。

### 4.4 人工实机验收清单（遵守 `quality-guidelines.md`，不由 Agent 启动应用或服务）
- [ ] 全新配置（`!configured`）：首次密码提示清晰、不报错 `10061`；一键开启局域网模式后立即可打开浏览器与生成手机扫码二维码。
- [ ] 切换「设置 -> 通用 -> 界面语言」（`zh-CN` ↔ `en-US`）：确认所有新文案、错误提示、横幅与 24 小时时间格式正常。
- [ ] 浅色/深色主题与窗口宽度 `1200×800` / `900×600` / `<760px`（`350×600`）：无横向滚动、按钮与分段控件折行自然。
- [ ] `Esc` 键关闭设置页（含折叠区展开/收起后），键盘 `Tab` 不落入折叠隐藏控件。
- [ ] DHCP 切换网卡 IP 后出现一键修复横幅并可单点恢复；独立远程服务器配置在切换模式与停止本机服务时完好保留。
