# Verification — 远程连接配置体验简化（V1.5.4）

> 依据独立只读验证（`#29`）汇总跨层契约、安全红线、自动化测试与 GitNexus 变更影响核验结果。遵循 `quality-guidelines.md`，未由 Agent 启动应用或生产服务，实机双语/浅深主题/`<760px`/DHCP 切换交由人工验收。

## 1. 跨层 IPC 与 DTO 契约核对（100% 一致）

- **Tauri 命令**（`src-tauri/src/lib.rs:864-865` ↔ `src/shared/lib/webServer.ts:59-68`）：
  - `web_remote_enable_local` (`request: EnableLocalWebRequest`) ↔ `webServerApi.enableLocal(request)`；`result.device` 经 `webDeviceStatusSource.applyOrdered` 同步发布。
  - `web_remote_disable_local` ↔ `webServerApi.disableLocal()`；`result.device` 经 `webDeviceStatusSource.applyOrdered` 同步发布。
  - 既有 `web_server_*` 与 `web_device_*` 签名保持 100% 向后兼容。
- **DTO 字段（camelCase）**：
  - `EnableLocalWebRequest`（10 项字段）、`LocalWebStatus`（`server`, `device`）、`WebServerStatus` 增量字段（`adminUsername`, `preferredInterface`, `bindIpMissing`, `suggestedRebindIp`）、`AuthStatusResponse.trustedNetwork`（`#[serde(default)]`）两端完全对齐。
- **稳定错误码**：`"admin_password_required"`（`web_remote.rs:71` ↔ `webNetworkGuidance.ts:46`）与既有信任/Origin 错误码完全一致。

## 2. 安全与行为核验（全部通过）

- 非回环 HTTP 绝不静默开启：`validate_config`、`normalize_public_url`（高风险门禁未改动）与 `WebLocalAccessScope.tsx` 显式风险勾选一致。
- `AuthStatusResponse.trustedNetwork` 仅在已认证状态返回 `state.config.trusted_network`，未登录请求恒返回 `false`（由 `auth_status_exposes_trusted_network_only_when_authenticated` 锁死）。
- `web_remote_disable_local` 仅当 `is_loopback_device_url(&profile.server_url)` 为真时停止 `web_device`，远程 `wss://` 配置不受影响。
- `LocalAutoPair` 仅限嵌入式受管服务（独立 `apps/server` 恒为 `None`），在 `run_with_shutdown_ready` 绑定监听与 `configure_admin` 之后于 `BEGIN IMMEDIATE` 事务中幂等执行；复用已有 keyring 令牌，启动失败仅回滚当次新铸造令牌；`src-tauri/src/lib.rs:529-539` 已确保 `web_server::auto_start` 先于 `web_device::auto_start`。
- 前端草稿修订号与 `scopeTouchedRef` 防止 2s 轮询覆写未保存编辑；Option B 首次密码提示清晰（未配置时不显示“留空表示保持不变”）；零硬编码可见文案，`zh-CN` / `en-US` 键集 100% 对齐；`apps/web/dist` 与 `apps/web/dist/tap` 均已通过根级 `npm run web:build` 完整构建。

## 3. 自动化验证矩阵

| 检查项 | 结果 |
| --- | --- |
| `npm run check:architecture -- --strict` | **PASS**（1578 文件，0 超 2000 行，0 违规） |
| `npx tsc --noEmit` | **PASS**（0 错误） |
| `npm --prefix apps/web run typecheck` | **PASS**（0 错误） |
| `npm --prefix apps/web-tap run typecheck` | **PASS**（0 错误） |
| `npm run build`（`tsc && vite build`） | **PASS**（0 错误） |
| `npm run web:build`（Classic + Tap） | **PASS**（`apps/web/dist` 与 `apps/web/dist/tap` 齐全） |
| `node --test`（5 组目标套件：`webNetworkSettings`, `webDeviceStatus`, `ccConnectRemoval`, `webPairingLifecycle`, `browserAccess`） | **PASS**（38/38） |
| `node --test`（4 组设置套件：`settingsDialog`, `settingsFocus`, `settingsPresentation`, `settingsIcons`） | **PASS**（12/12） |
| `node --test scripts/settingsEscape.browser.test.mjs` | 8/9 通过；1 项预存无关失败（`L113` Playwright 严格选择器命中 `SettingsModal` 自身输入框，该测试替身未引用改动组件，且本次未改动 `SettingsModal.tsx`） |
| `cargo test --manifest-path crates/web-protocol/Cargo.toml` | **PASS**（8/8） |
| `cargo test --manifest-path apps/server/Cargo.toml` | **PASS**（75/75：61 单元 + 7 `auth_reliability` + 6 `reconnect` + 1 `tap_static`） |
| `cargo test --manifest-path src-tauri/Cargo.toml --lib web_remote` | **PASS**（3/3） |
| `cargo test --manifest-path src-tauri/Cargo.toml --lib web_server` | **PASS**（7/7） |
| `cargo test --manifest-path src-tauri/Cargo.toml --lib web_device` | **PASS**（20/20） |
| `cargo check`（`apps/server` & `src-tauri`） | **PASS**（0 警告） |

## 4. GitNexus `detect-changes --scope all --repo .`

- **完整扫描**（无 `partial` / `truncated`，exit 0）：34 文件、97 符号。
- **受影响执行流（8 条）**：全部源于 `src-tauri/src/lib.rs::run`（Tauri 启动入口交换 `web_server::auto_start` 与 `web_device::auto_start` 顺序并注册两个新命令），`risk: high` 源于入口函数本身，变更范围经核查严格收敛无副作用。

## 5. 校验引导与过期文案修复补充验收（ux-fixer）

- **过期文案清理**：`settings.zh-CN.ts` 与 `settings.en-US.ts` 已全面清除旧的「高级网络设置」/「Advanced network settings」表述，所有本机/远程错误提示均指向当前真实控件与折叠区名称，并由单测锁死回归。
- **结构化错误映射与自动引导**：`webNetworkGuidance.ts` 新增 `webServerErrorGuidance` / `webDeviceErrorGuidance`，将前置校验及后端错误映射至目标控件（`lanTrust`、`domainOrigin`、`adminPassword`、`adminUsername`、`advancedBind`、`advancedPort`、`serverUrl`、`publicAccessUrl`、`remoteTrust`），支持自动切页/展开折叠区、平滑滚动聚焦、~2.4s `.settings-attention-target` 主题高亮与一键跳转按钮；消除 `status.lastError` 与内联要求提示重复展示的问题，且绝不自动勾选内网 HTTP 信任同意。

## 6. UI/UX 视觉打磨补充验收（ui-polish）

- **分段选项卡（`SegmentedControl`）浅/深双模式对比度**：在 `src/styles/components/settings.css` 升级 `.settings-scope .settings-segmented*` / `.mantine-SegmentedControl-*`（含初始化前 `::before` 回退态），采用明显凹陷的轨道底色、主色微透背景 + 内描边 + 轻投影滑块以及高对比度粗体选中文字。
- **网卡分类过滤与可选卡片网格**：`webRemoteMode.ts` 新增 `classifyNetworkInterfaces`（同步赋能 `pickPreferredLanInterface`），默认过滤回环、`0.0.0.0`/`::`、APIPA `169.254.x.x`、IPv6 `fe80::/10` 与组播地址，按 `lan` / `vpn` / `other` 分类并始终保留 `currentBind`；`WebLocalAccessScope.tsx` 替换为 2 列自适应 `.settings-nic-grid` 卡片网格（`<760px` 及窄容器自动折叠为 1 列），虚拟/代理网卡与 IPv6 收纳至「显示其他虚拟网卡 / IPv6 (N)」折叠开关，更新中英文文案并保持 100% 键集对齐。
- **高级设置与远程表单输入框水平对齐**：为 `WebServerSettingsSection.tsx`、`WebDeviceSettingsSection.tsx` 与 `WebLocalAccessScope.tsx` 中 `.settings-form-grid` 表单项统一配置 `inputWrapperOrder={["label", "input", "description", "error"]}`，补齐 `.settings-input-wrapper + .settings-field-description` 间距并修正 `.settings-attention-field` 1px 边距偏差。

## 7. 待人工实机验收项

- [ ] 全新未配置状态下开启局域网模式、设置首次密码、打开浏览器与手机扫码。
- [ ] 切换「设置 → 通用 → 界面语言」（`zh-CN` ↔ `en-US`）核对文案、错误提示与 24 小时制时间格式。
- [ ] 浅/深主题及 `1200×800` / `900×600` / `<760px`（`350×600`）窗口宽度与 `Esc` / `Tab` 焦点表现。
- [ ] DHCP 切换网卡 IP 后的一键恢复横幅，以及独立远程服务器配置在切换模式与停止本机服务时的保留性。
