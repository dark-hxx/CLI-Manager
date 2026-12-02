# PRD — 远程连接配置体验简化（V1.5.4）

## 1. 背景与目标

当前「设置 -> 远程连接」页面平铺展示两个独立底层设施卡片——「本机 Web 服务」（服务端监听/来源/凭据）与「Web 设备连接」（桌面端 `/ws/device` 客户端/配对/手机扫码）——导致最常见的“在本机开启 Web 服务并用手机或局域网浏览器访问”场景需要 **11–18 步** 手动操作，且存在多项高摩擦陷阱：

- 必须先手工「保存」再「启动」/「连接」，缺少未保存草稿提示。
- 本机场景下 `allowedOrigin` 与设备侧 `publicAccessUrl`、`trustedNetwork` 两个开关重复配置，且 `useLocalServer()` 仅填 WS 地址不填扫码地址。
- 即使连接同一台电脑上的嵌入式服务，用户仍需手工打开浏览器登录、生成配对码并完成一次自我配对，否则无法使用手机扫码。
- 应用启动时 `web_device::auto_start` 早于 `web_server::auto_start` 执行，导致本机模式下出现 `os error 10061` 连接拒绝告警。
- 首次未配置管理员密码时，密码框占位符仍提示“留空表示保持不变”；服务运行后访问地址仅为纯文本，缺少一键打开/复制与即时扫码入口。
- 局域网 DHCP 切换导致已选网卡 IP 失效时缺少一键重新绑定引导；Web 端 `apps/web/src/BrowserAccess.tsx` 仅允许 `https:` 生成手机扫码，与桌面端受信任局域网 HTTP 能力不一致。

**目标版本**：`V1.5.4`

**核心目标**：在**零放宽安全红线**的前提下，将“从首次打开设置到手机/浏览器可用”的核心路径压缩为 **3 步以内**（选访问范围 -> 设管理员密码/确认内网风险 -> 一键开启并扫码/打开），同时完整保留独立远程服务器、HTTPS 反向代理、多设备及 Dev/Release 并存等全部高级场景。

---

## 2. 已确认需求范围

### 2.1 模式拆分（Local Mode vs Remote Server Mode）
- 顶部提供清晰模式切换（对齐 Linear/Raycast 设置视觉契约）：
  1. **本机 Web 服务（默认）**：面向 80%+ 用户，统一编排本机嵌入式 Web 服务与同机设备连接，隐藏两张底层设施卡的割裂感。
  2. **连接远程服务器**：面向已单独部署 `apps/server`（VPS/NAS/其他主机）的用户，仅展示远程连接配置（WS 地址、公网浏览器地址、设备名、远程信任开关、配对码与扫码），不显示本机服务噪音。
- **自动模式探测**：若升级用户已配置指向非本机的远程 `serverUrl` 且本机服务未运行，默认进入「连接远程服务器」模式，避免已有远程用户升级后迷失。

### 2.2 本机模式核心体验
1. **三合一访问范围（Access Scope）**：
   - **仅本机访问**：绑定 `127.0.0.1`，无需信任开关、无需手填 Origin。
   - **局域网或虚拟组网（LAN / Tailscale / NetBird）**：选择本机网卡 IP（自动推导 `http://<ip>:<port>` 作为 Origin 与扫码地址），并展示**单一明确的风险告知与显式勾选**（用户主动勾选后同步服务与本机设备扫码所需配置，绝不静默默认开启）。
   - **自定义域名 / HTTPS 反向代理（Nginx / Cloudflare Tunnel / frp）**：绑定回环或指定地址，填写精确 `https://...` Origin（自动启用 `Secure` Cookie，不开启内网 HTTP 信任），扫码地址自动复用该公网 HTTPS Origin。
2. **管理员密码策略（Option B — 首次显式密码）**：
   - 未配置（`!configured`）时，在主流程中醒目要求设置管理员密码，占位符明确提示“首次开启需设置管理员密码”（禁止显示“留空表示保持不变”）。
   - 已配置后，主流程不再强占位，折叠为「修改管理员密码」入口，留空即保持现有密码不变；用户名默认为 `admin`，可在密码/安全区按需修改。
3. **一键开启 / 保存并重启 / 停止服务 + 本机自动配对**：
   - 单一主操作按钮根据状态与草稿脏状态动态呈现「开启 Web 服务」/「保存并重启」/「停止服务」，自动完成保存配置 -> 启动本机服务 -> 本机同机 `clientId` 自动配对 -> 回环连接本地设备。
   - 本地模式停止服务时，若当前设备连接指向本机回环服务则联动断开（避免残留 `10061` 重连报错），但**不破坏**用户指向远程服务器的配置。
   - 取消本机模式下必须手工去浏览器粘贴配对码才能用手机扫码的门槛；仍保留手动配对/重置设备身份能力于高级区。
4. **运行就绪操作栏（Ready-state Action Bar）**：
   - 本机服务运行并就绪后，顶部直接呈现可点击访问地址、「在浏览器打开」、「复制地址」按钮，以及满足非回环条件时的即时「手机扫码访问」二维码入口（支持 Classic `/` 与可选 Tap `/tap/` 入口说明）。
5. **DHCP / 网卡 IP 变更一键恢复**：
   - 记录首选网卡名（或检测已保存的具体网卡 IP 已不在当前本机网卡列表中）时，展示明确的双语提示横幅并提供「一键更新为当前网卡 IP 并重连」操作。
6. **统一折叠「高级设置」**：
   - 收纳端口、手动监听地址覆盖（含 `0.0.0.0` / `::`）、设备名称、本机模式统一开机自启开关、终端输出批处理上限（`webTerminalBatchKiB`）、壁纸上传、重置设备身份等低频项。

### 2.3 启动竞态修复与 Web 端二维码对齐
- **修复自启动顺序（`os error 10061`）**：调整 `src-tauri/src/lib.rs` 启动编排，确保本机模式自启时嵌入式 Web 服务先就绪再触发本地设备连接，消除冷启动瞬间 `10061` 误报；且本机服务自启若检测到已存在回环设备配置与凭据，自动触发本机自动配对自愈（兼容 `web-server.db` 重建）。
- **Web 端受信任局域网 HTTP 手机扫码对齐**：在 `AuthStatusResponse` 新增增量字段 `trustedNetwork`（`api::auth_status` **仅在已认证用户会话时暴露**，绝不向未登录调用方泄漏服务端网络配置），并更新 `apps/web/src/BrowserAccess.tsx`，使浏览器在受信任非回环 HTTP 场景下与桌面端 `WebMobileAccess.tsx` 一致允许生成手机扫码票据，同时继续禁止回环地址生成二维码、兼容旧服务端默认 `false`（仅 HTTPS）并保持 `Secure` Cookie 与精确 Origin 校验。

---

## 3. 不可妥协的安全与架构红线

来源于 `.trellis/spec/backend/web-service-contracts.md`、`docs/web-network-access.md` 与 `.trellis/research/web-auth-connection-reliability.md`：

1. **非回环 HTTP/WS 必须显式授权**：本机服务默认回环 + 手动启动；任何非回环 HTTP 监听必须由用户显式勾选风险确认（或提供 `https://` Origin），禁止按网卡 IP 段静默开启。远程模式下设备连接的非回环 `ws://` 与 HTTP 扫码地址同样保持显式独立授权。
2. **精确 Origin 与 Cookie 策略**：`/ws/browser` 与带凭据 CORS 严格校验精确 Origin（拒绝 userinfo、query、fragment、子路径）；忽略未受信任的转发协议头，严格按已配置 `https://` Origin 决定 `Secure` Cookie；`0.0.0.0`/`::` 仍强制要求明确 Origin；非自定义域名的具体网卡自动 Origin 随网卡/端口变更同步，自定义域名/反代 Origin 不被覆盖。
3. **凭据与 Token 隔离**：管理员密码无默认值、仅存系统原生凭据库（不落明文配置、不回传 WebView）；仅用户名或密码实际变更时撤销旧浏览器 Cookie 与未兑换手机票据，保留用户 ID 与已有设备配对；配置应用或启动失败时必须同时回滚配置与原生凭据。`deviceToken` 按 `clientId` 存于原生凭据库，SQLite 仅存 SHA-256 哈希，永不进入前端/日志/JSON。
4. **手机扫码最小权限**：二维码 URL 仅在 fragment（`#...`）携带短期单次票据，绝不包含 `deviceToken` 或 `127.0.0.1`；手机端必须经明确确认后才兑换为单设备 `device_scope` 的 `HttpOnly` Cookie。
5. **本机自动配对边界**：仅限嵌入式受管服务在 `run_with_shutdown_ready` 完成端口绑定与 `configure_admin` 之后、在同一 SQLite 连接内原子执行；严格幂等且绑定当前渠道 `clientId`；若 keyring 已存在当前 `clientId` 的设备令牌则直接复用（避免本机/远程切换破坏已配对远程令牌），启动失败回滚时仅删除本次新铸造的令牌；保留 Dev（`web-device.dev.json`）与 Release（`web-device.json`）共享 `machine-id` 但独立 `clientId` 的隔离，绝不影响独立部署的 `apps/server` 行为。
6. **端口先绑定、状态后变更与既有契约保护**：嵌入式服务先成功绑定监听端口（含具体网卡时的双监听 IPv4 回环入口），再打开 SQLite / 同步凭据 / 自动配对；启停与配置应用串行化，停止超时保持 `stopping` 禁止并发重入；不修改高风险函数 `normalize_public_url` 及既有 `WebDeviceProfile` 持久化 Schema，保持 `scripts/ccConnectRemoval.test.mjs` 与 `scripts/webPairingLifecycle.test.mjs` 等回归契约有效。
7. **表单草稿与状态源隔离**：后台轮询、原生事件与启停失败绝不覆盖未保存编辑草稿；仅初次未编辑加载与匹配提交版本的成功保存可同步草稿；设备连接状态继续统一走 `webDeviceStatusSource` 共享订阅（复用全局 3 秒探测，合并并发、拒绝迟到回执）。
8. **架构与视觉契约**：所有手写文件 `< 2000` 物理行（目标单组件 `< 600` 行），通过 `npm run check:architecture -- --strict`；对齐 `.trellis/spec/frontend/settings-visual-contracts.md`（Linear/Raycast `SettingsSection` / `SettingsRow` / `.settings-callout` / `.settings-form-grid` / `.settings-disclosure-trigger`，左对齐流式布局、`<760px` 紧凑适配、`zh-CN` & `en-US` 双语同步、`Esc` 正常关闭设置页）。

---

## 4. 完整场景矩阵（含 `fix-triage-guide.md` §5 维度）

| 维度 | 必须覆盖的场景与预期行为 |
| --- | --- |
| 首次安装（冷启动） | 默认进入「本机 Web 服务」+「仅本机访问」，未启动、无 `10061` 报错；密码框清晰提示首次必填；填入密码一键开启后立即可在浏览器打开且同机设备已自动配对在线。 |
| 局域网 / Tailscale / NetBird HTTP | 选「局域网或虚拟组网」+ 目标网卡 -> 自动推导 `http://<ip>:<port>` -> 展示显式风险勾选框 -> 勾选并一键开启 -> 同机设备走回环 `127.0.0.1` 自动配对上线，就绪栏立即可生成手机扫码二维码且 Web 端 `BrowserAccess` 同步支持生成二维码。 |
| Nginx / Cloudflare HTTPS 反向代理 | 选「自定义域名 / HTTPS 反向代理」-> 填 `https://cli.example.com` -> 监听默认回环、自动启用 `Secure` Cookie、不要求勾选内网 HTTP 信任；同机设备仍走本地回环 WS，手机二维码自动使用 `https://cli.example.com`。 |
| 连接独立远程服务器 | 切到「连接远程服务器」（或升级用户已有非本机 `serverUrl` 且本机服务未运行时自动选中）-> 保留 `wss://` 校验、独立远程内网信任开关、手动生成配对码、远程扫码公网地址与断开/重连，不误启动或停止本机服务。 |
| 既有本机用户升级 | 已保存 `web-server.json` + 原生管理员密码的用户升级后：`configured=true`，密码区折叠为「修改管理员密码」；现有 Origin/网卡/配对/设备令牌保留，修改网卡或端口后一键「保存并重启」生效且保留有效设备配对。 |
| DHCP / Wi-Fi 切换导致网卡 IP 消失 | 已保存的具体非回环网卡 IP 不在当前 `interfaces` 列表时，界面显示双语恢复提示并匹配推荐网卡（优先同名网卡），点击一键更新 IP 并重启/重连即可恢复。 |
| 正式版与开发版并发（Dev + Release） | 共享 `.cli-manager/machine-id`，保持 `web-device.json` 与 `web-device.dev.json` 独立 `clientId`；本机自动配对仅写入当前运行渠道的 `clientId` 与 keyring 条目，互不顶号、互不覆盖。 |
| 窗口焦点 / 最小化 / 托盘 | 切换窗口、失去焦点、关闭/重开设置抽屉或最小化到托盘后，`cli-manager-web-daemon` 与嵌入式服务持续运行；重开设置立即回放 `webDeviceStatusSource` 最新快照且不覆盖未保存编辑；`Esc` 正常关闭设置且不被隐藏抽屉阻挡。 |
| UI 展示模式与窄窗口（`<760px`） | 展开侧栏、折叠侧栏、紧凑嵌入式侧栏及 `<760px` 窄设置窗下均无横向溢出，模式切换、访问范围与操作栏自适应折行；`zh-CN` / `en-US` 实时切换全部文案与错误提示，不改变 24 小时时间格式。 |
| 分屏 / 多会话 / Workspan / 专注模式 | 远程连接配置与设备传输属于设备级状态，与目标 pane、分屏树、Workspan 切换和专注模式解耦；确认不受影响且不中断既有终端会话。 |
| 运行环境 / Worktree / CLI Hook | 本地 PowerShell/CMD/Pwsh、WSL、Worktree（含 `.git` 文件）与 CLI Hook 安装状态不参与本机监听与远程连接配置链；确认无关且保持原操作校验边界。 |

---

## 5. 验收标准

1. **核心路径步数**：全新安装开启本机局域网服务并可用手机扫码 <= 3 步核心交互（选访问范围与网卡 -> 设密码并勾选内网风险 -> 一键开启），消除手工保存、手工填回环 WS、手工填第二遍扫码 URL、手工本机配对 4 类冗余操作。
2. **零 `10061` 竞态**：本机模式开机自启时先就绪嵌入式服务再连接本地设备；停止本机服务时联动断开指向本机的设备连接；全新安装未启用本机服务时不出现连接拒绝红错。
3. **安全与回归全绿**：
   - `apps/server` 单元测试与集成测试全绿（含本机自动配对幂等/回滚、Argon2/Cookie/Origin、独立部署环境变量语义不变）。
   - `src-tauri` `cargo fmt --check`、`cargo check`、`cargo test`（含 `web_server` / `web_device` / 统一本机启停 / DHCP 检测 / TLS 与回滚测试）全绿。
   - 前端 `npx tsc --noEmit`、`npm run web:typecheck`、`npm run tap:typecheck`、`npm run build`、`npm run web:build`、定向测试（含 `webNetworkSettings.test.mjs`、`webDeviceStatus.test.mjs`、`settingsPresentation.test.mjs`、`settingsDialog.test.mjs`、`settingsFocus.test.mjs`）全绿。
   - `npm run check:architecture -- --strict` 零违规。
4. **文档与交付记录同步**：实现交付时同步更新 `.trellis/spec/backend/web-service-contracts.md`、`docs/web-network-access.md`、`CHANGELOG.md`（`V1.5.4`）与 `docs/功能清单.md` 对应板块。
