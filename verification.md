# Windows · 2027-01-01 · 局域网远程改从插件市场安装（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。主程序不再内嵌 `fardock.clim-remote`，只保留旧内嵌版 0.1.4–0.1.10 的指纹。插件源码、SDK 副本和原生插件构建流程放进插件仓库的本地分支 `feat/clim-remote`，版本 0.1.11。
- **自动化验证**：
  - 宿主测试：`plugins::` 105 通过、8 忽略；其余 1149 通过、24 忽略。`cargo clippy --all-targets --locked` 无错误，仍有告警，未逐条与改动前对比。
  - 7 个旧内嵌包的清单和程序哈希与指纹表一致。新增测试覆盖旧版免开发者模式、更新为官方签名版、改动过的包不受信任。
  - 插件仓库：`clim-remote` 127 通过；`test_store.py`、`test_scan.py` 通过；在 Windows x64 上构建 0.1.11 并用临时密钥签名通过。
  - 跨进程 E2E（0.1.11 未签名包）：通过。
- **未验证**：没有做实窗检查；没有用真实市场安装或更新；两个 GitHub 工作流没有运行过；没有重新打包主程序，也没有在双机上测试。
- **发布顺序**：先在市场上架 0.1.11，再发布去掉内嵌插件的主程序，否则新用户装不到局域网远程。
- **回滚**：还原本次改动即可恢复内嵌。已更新为官方签名版的用户，需先卸载插件（保留数据）才能换回内嵌版。

# Windows · 2027-01-01 · 远程项目管理、文件与信息栏（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。`clim-remote` 升到 0.1.8 并重新打包内置。远程主机、目录、项目的右键菜单补全新建、编辑、克隆、移除、移动、置顶和外观；远程项目可用文件面板；远程标签的信息栏改为显示对方电脑的数据。
- **自动化验证**：
  - 宿主全量测试 1160 通过、26 忽略；`clim-remote` 124 通过。两边 `cargo fmt --check` 无差异。
  - 跨进程 E2E（内置的 0.1.8 包，被控端以无界面方式运行同一个程序）：通过。新增检查：读写文件、拒绝旧修订号和项目外路径、新建、重命名、列目录、Git 状态、系统状态、修改项目、环境变量不能读回但对新终端生效。
  - 宿主 `cargo clippy --all-targets --locked`：无错误，仍有告警；其中远程、插件、编辑器和工作区相关的 9 处经 `git blame` 确认都在以前提交的行上，其余在本次未改的文件里。插件有 1 条已有告警。
- **未验证**：
  - 没有做实窗检查。当时 Windows 会话已断开，截图全黑，菜单、表单、文件面板和信息栏的外观与点击都没有看过。
  - 被控端为桌面版时，经授权写入真实项目树的通路只有单元和集成测试，没有用两个桌面程序跑通。
  - 没有双机、Linux、macOS 验证；插件的 Unix 代码没有编译过。没有重新打包主程序。
- **回滚**：还原本次提交即可，工作区文件格式没有变化。旧版主程序或插件作为对端时，新入口显示「对方版本不支持」。

# Windows · 2027-01-01 · 远程标签的今日项目用量（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。`clim-remote` 升到 0.1.7，新增只读方法 `usage.today`；远程标签的「今日项目用量」改为显示被控端统计的数据。
- **自动化验证**：
  - 宿主测试：`plugins::` 97 通过、8 忽略；其余 1050 通过、18 忽略。`clim-remote` 107 通过。
  - 跨进程 E2E（用内嵌的 0.1.7 包）：通过。新增一步：在被控端写入合成 Codex 日志，主控端读到的四类 Token 与日志一致。
  - 宿主与插件 `cargo fmt --check`、`cargo clippy --all-targets --locked`：无错误。插件仍有 1 条已有告警；宿主仍有告警，未逐条与改动前对比。
- **未验证**：没有做实窗检查，没有双机、Linux、macOS 验证，也没有用真实会话日志核对总数；没有重新打包主程序。

# Windows · 2027-01-01 · 远程标签的实时统计（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。`clim-remote` 升到 0.1.6。被控端没装 Hook 时，按进程证据找到终端里 CLI 正在写的会话日志并推给主控端；断线后自动重新订阅；远程标签的「今日项目用量」当时显示「—」，不再显示本机数字（后续见上一节）。
- **自动化验证**：
  - `cargo test --locked plugins::`：97 通过、8 忽略；其余宿主测试 1046 通过、18 忽略；`clim-remote` 99 通过。
  - 跨进程 E2E（用内嵌的 0.1.6 包，新增无 Hook 时收到日志）：通过。
  - 宿主与插件 `cargo fmt --check`：通过。宿主 `cargo clippy --workspace --all-targets --locked`：无错误，仍有告警，未逐条与改动前对比；插件 `cargo clippy --all-targets --locked`：无错误，1 条未使用字段告警。
  - `scripts/package.ps1 -Profile release`：通过。`scripts/test-installer.py`：通过；它用替身程序检查安装脚本，不是安装本次的安装包。
  - 真实 codex-cli 0.180.0 配合本地假模型服务：全程打开会话日志，能由系统接口查到持有进程。只验证了查找依据，没有经过远程链路。
- **实窗验证**：主控端是打包出的 release 主程序，使用隔离数据，经 `127.0.0.1` 连接，浅色主题。被控端是同一插件的无界面 Agent，终端里运行写合成日志的替身 CLI，均未装 Hook。
  - Codex：会话编号、分支、消息数、时长、Token、趋势、模型、上下文、工具调用都有数据，并随日志增长；数值与合成日志一致。替身所用模型没有单价，费用显示「未配置单价」。
  - Claude Code：Token、费用、工具调用有数据；其余卡片当时未打开，未核对。
  - 手动断开再连接：统计补上断线期间的记录，没有重复计算。
- **排查记录**：桌面版被控端按系统登录环境启动终端，不用测试实例的 `PATH` 和配置目录，因此启动了真实 Claude Code。停在目录信任提示时退出，未确认信任，未发送内容；随后改用无界面 Agent。
- **未验项**：桌面版被控端配合真实 CLI 的完整链路、两台电脑联调、被控端重启后的恢复、深色主题、macOS/Linux、在真实安装上更新。
- **已知限制**：远程 Antigravity 没有 Hook 时仍无数据。安装包另含工作区里一处未提交的改动（`src/terminal_tabs.rs`，远程标签显示工具图标），不属于本次提交。

# Windows · 2027-01-01 · 远程主机按系统显示图标（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。`clim-remote` 升到 0.1.5，握手多报一项可选的 Linux 发行版编号；主控端记住对方系统，离线也显示。
- **自动化验证**：
  - `cargo test --locked plugins::`：97 通过、8 忽略；其余宿主测试 1045 通过、18 忽略；`clim-remote` 94 通过。
  - 跨进程 E2E（用内嵌的 0.1.5 包）：通过。
  - 宿主与插件 `cargo fmt --check`：通过。宿主 `cargo clippy --workspace --all-targets --locked`：无错误，仍有告警，未逐条与改动前对比；插件未单独跑 clippy。
  - `scripts/package.ps1 -Profile release`：通过。`scripts/test-installer.py`：通过；它用替身程序检查安装脚本，不是安装本次的安装包。
- **实窗验证**：release 主程序，两个实例使用隔离数据，在独立桌面经 `127.0.0.1` 互连，浅色主题。
  - 没有系统信息的旧记录先显示通用服务器图标；连接后，由对方真实上报变为蓝色 Windows 图标，断开后变灰，仍显示 Windows。
  - macOS、Ubuntu、deepin、Debian、Fedora、Arch、其他 Linux：用合成的离线记录核对，图标和名称正确，状态点没有遮住图形。
- **未验项**：macOS、Linux 真机上报系统，以及这些图标在线时的品牌色；深色主题；两台电脑联调；在真实安装上更新。

# Windows · 2026-12-31 · 局域网远程改为内置插件（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未推送、未发布。`clim-remote` 0.1.4 嵌入 Windows x64 主程序，默认停用；点「启用」即启动，已启用的随主程序启动，不需要开发者模式。
- **自动化验证**：
  - `cargo test --locked plugins::`：97 通过、8 忽略；其余宿主测试 1044 通过、18 忽略；`clim-remote` 93 通过。
  - 跨进程 E2E（用内嵌的 0.1.4 包，覆盖配对、远程终端、撤销）：通过。
  - 宿主与插件 `cargo fmt --check`：通过。宿主 `cargo clippy --workspace --all-targets --locked`：无错误，仍有告警，未逐条与改动前对比。
  - `scripts/package.ps1 -Profile release`：通过，含安装包与便携包校验。`scripts/test-installer.py`：通过；它用替身程序检查安装脚本，不是安装本次的安装包。
- **实窗验证**：用打包出的 release 主程序，两个实例使用隔离数据，在独立桌面经 `127.0.0.1` 互连，浅色主题。
  - 全新数据首启：插件已在列表中、默认停用、没有监听端口。两端各点一次「启用」后运行并开始监听；退出后端口释放，重启后自动恢复监听。
  - 「管理」页来源显示「随主程序附带」，展开后只有停止与重启，没有卸载。
  - 被控端共享记录缺少目录时，启动后自动补齐；主控端按「业务 / 后端」层级显示。
  - 主控端启动远程 Claude Code，显示了它的目录信任提示；没有继续操作，未发送任何内容。
  - 「远程桌面」两个输入框为单层边框、没有「确定」；填好后直接点「连接」，填写的地址生效（用未监听的端口，按预期报连接失败）。
- **排查记录**：首轮被控端启用后显示「插件无响应」，原因是测试数据把 `group` 写成 `null`，插件读取失败后退出。程序自身只写数组；改正测试数据后从头复测通过。插件启动即退出时，界面也显示「插件无响应」，看不出具体原因，本次未改。
- **未验项**：在真实安装上更新、两台电脑联调、从手动安装的旧版升级的实窗操作（有自动化测试）、深色主题、macOS/Linux。
- **已知现象**：在没有打开标签的远程项目上双击会打开两个终端（单击已会打开一个），本次未改。

# Windows · 2026-12-31 · 远程 Git 面板本地安装包（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，宿主代码为 `85ab888f`；`clim-remote` 升到 0.1.2。未签名、未推送、未发布。
- **自动化验证**：
  - `scripts/package.ps1 -Profile release`：通过，含安装包与便携包校验；`scripts/test-installer.py` 隔离安装、更新、卸载：通过。
  - `plugin.py check / smoke --command manage / pack`：通过。
  - 跨进程 E2E（用打包后的 0.1.2）：首次失败，原因是测试仍要求「仅观看」能新开终端，而被控端自 `90880900` 起拒绝。改为断言拒绝新开、允许只读接入已有会话后**通过**。E2E 不覆盖 Git 面板。
- **未验项**：新安装包未在真实环境安装；Git 面板的实窗点击、双机联调、macOS/Linux。宿主 clippy 的原有告警未处理。

# Windows · 2026-12-31 · 侧栏远程主机的按钮与菜单（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未提交。只改宿主：新增 `src/tree/remote_menu.rs`，改 `src/tree/remote.rs`、`src/tree.rs`、`src/workspace.rs`、`src/terminal_tabs/close.rs`；协议与插件不变。
- **自动化验证**：
  - `cargo fmt --all -- --check`：通过
  - `cargo test --workspace --locked`：**1118 通过、0 失败、26 忽略**（新增 3 项：重试中的主机给出取消、目录范围不误含同名前缀、折叠全部目录包含中间层级）。期间有一次全量运行 `mutation_refuses_link_parent_and_link_rename` 在创建符号链接时报 os error 2，原因未查明，未改动该模块；单独复跑 5 次和随后全量复跑均通过
  - `cargo clippy --workspace --all-targets --locked`：无错误；原有告警未处理，本次改动行没有新增
- **实窗验证**：debug 版配合隔离的 `FARDOCK_HOME`，在独立的隐藏桌面运行，本机自连、合成项目、浅色主题。
  - 已点击并确认结果：「+」打开远程面板；点离线主机连接；「启动本目录」打开两个项目；已有标签时「打开终端」不重复新开；向下分屏；目录「关闭标签」关掉 3 个；不可达主机重试时显示原因，点取消后回到离线。
  - 已看画面：主机、目录、项目三种右键菜单和悬停按钮。
- **未验项**：没有逐一点击向右分屏、复制、重命名、展开 / 折叠全部目录、断开、活跃会话挂接 / 结束；32 个标签上限、深色主题、双机联调、macOS/Linux。

# Windows · 2026-12-31 · 远程记录多条显示与主机改名（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，代码提交 `0a3e457f`。
  - 宿主：新增能力 `ui.panel.records.v1`（每卡 32 行、控件与按钮合计 200）；记录行内联改名；侧栏「远程主机」右键「重命名」；改名后同步已打开标签的主机名。
  - `clim-remote` 0.1.1：每张记录卡最多 20 台；自定义名称与电脑名分开保存；新增 `workspace.rename_host`。
- **自动化验证**（在该提交的干净工作树上，附加本次 E2E 断言）：
  - 宿主全量单测：**1115 通过、0 失败、26 忽略**。与 release 构建、E2E 同时运行时 `bridge_stress_keeps_main_rpc_ping_fast_and_tracks_v2_terminals` 曾超时一次，构建结束后全量复跑及单独 3 次均通过。
  - `clim-remote`：`cargo test` **38 通过**，`cargo clippy --locked --all-targets -- -D warnings` 通过；两边 `cargo fmt --check` 通过。
  - `plugin.py check / smoke --command manage / pack`：通过。
  - 跨进程 E2E（新增改名、留空恢复电脑名断言）：**通过**。
  - `scripts/package.ps1 -Profile release`：通过，含安装包与便携包校验。
- **未验项**：实窗点击与截图、双机联调、macOS/Linux。宿主 clippy 的原有告警未处理，本次改动行没有新增。

# Windows · 2026-12-30 · 被控记录与主控记录的显示（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未提交。
  - 宿主与 `plugin-sdk`：`ui.panel.rows.v1` 新增 `dashboard.aligned`（同序卡片同排等高）和信息行 `status`（两行记录）；菜单按 `danger` 显示红字，左上「清空共享项目」因此也变红。
  - `clim-remote`：两张记录卡重排；设备名取本机电脑名；记录对方 IP，连接、断开时间落盘；重连循环按批次号区分，取消后可立即重连。
- **自动化验证**：
  - `cargo fmt --all -- --check`、`clim-remote` 的 `cargo fmt -- --check`：通过
  - `cargo test --workspace`：**1115 通过、0 失败、26 忽略**
  - `clim-remote`：`cargo test --locked` **37 通过**，`cargo clippy --locked --all-targets -- -D warnings` 通过
  - `plugin-sdk`：`cargo test --locked` **16 通过**；`tap-code`：`cargo check --locked --all-targets` 通过
  - `plugin.py check / smoke --command manage / pack`：通过（包输出到临时目录，未更新 `target/dist`）
  - 跨进程 E2E（`e2e_remote_plugin_package_bridge_pair_terminal_and_revoke -- --ignored`，新增记录卡在线状态、地址和设备名断言）：**3.14s 通过**
- **实窗验证**：debug 版配合隔离的 `FARDOCK_HOME`，在独立的隐藏桌面运行并截图，记录为合成数据，在线状态为本机自连。已看浅色主题的离线、在线、重试、「•••」菜单、最小宽度 820，以及深色主题下一侧为空。
- **未通过**：`cargo clippy --workspace --all-targets -- -D warnings` 仍是原有 24 条，本次没有新增。
- **未验项**：双机联调、授权撤销与版本不兼容的红点画面（撤销状态有自动化测试）、超过 5 条记录的画面、macOS/Linux。

# Windows · 2026-12-30 · 远程终端不显示与项目目录分组（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`，未提交。
  - 远程标签的 `project` 为 `0`，`Workspace::current()` 按当前项目过滤后恒为空，主区因此停在欢迎页。现在远程标签不按本机项目过滤；`read_files` / `refresh_file_git` 不再因远程标签活动而跳过本机读取；远程输出只识别网页链接。
  - 被控端按“目录 + 项目编号”保存共享项目（原先只按目录，同目录的多个项目只剩一个），重新共享时按本机项目树重排，增减后推送 `workspace.projects_changed`；主控端收到后更新列表。
  - 共享确认文案补全所属文件夹、默认工具、图标和颜色。
- **自动化验证**：
  - `cargo fmt --all -- --check`、`clim-remote` 的 `cargo fmt -- --check`：通过
  - `cargo test --workspace`：**1115 通过、0 失败、26 忽略**（新增 `remote_tab_shows_without_a_matching_local_project`、`output_from_another_machine_only_links_to_the_web`）
  - `clim-remote`：`cargo test --locked` **33 通过**，`cargo clippy --locked --all-targets -- -D warnings` 通过（新增同目录多项目、重排、推送三项测试，扩展客户端在线更新测试）
  - `plugin-sdk`：`cargo test --locked` **16 通过**；`tap-code`：`cargo check --locked --all-targets` 通过
  - `plugin.py check / smoke --command manage / pack`：通过（包输出到临时目录，未更新 `target/dist`）
  - 跨进程 E2E（`e2e_remote_plugin_package_bridge_pair_terminal_and_revoke -- --ignored`，新增在线共享后对端自动更新）：**3.18s 通过**
- **未通过**：`cargo clippy --workspace --all-targets -- -D warnings` 有 24 条，均不在本次改动的代码行。
- **偶发失败**：4 轮全量测试中有 1 轮 `cmd_cli_exit_keeps_the_same_pty_writable` 失败（与插件测试并行运行时，PowerShell 15 秒内无输出）；单独重跑 5 次、全量重跑 2 次均通过，未查明原因，本次未改 `src/terminal`。
- **未验项**：实窗点击远程项目后的终端画面与文件夹分组显示、双机联调、macOS/Linux。

# Windows · 2026-12-30 · 侧栏专用入口、主/被控记录与实时权限控制（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`。宿主新增插件中立 `"sidebar"` 菜单挂载点（`contributions.rs`、`mounts.rs`、`plugin-sdk/validation.py`、`src/tree.rs` 侧栏底部、`src/dock.rs` 右侧工具轨、`src/settings.rs` 「设置 → 插件」下方），插件安装启用后自动呈现「远程面板」入口、停用/卸载即自动消失（零 `Box::leak`）；`PanelAction` 新增向后兼容 `danger: bool`（红字危险内联操作）；优化 `SyncScope::describe` 为插件中立措辞；`clim-remote` 补齐 `host_project_id` 绑定态回显（选择器显示「已绑定」）、清空共享项目、全局与单设备 `read_only` 服务端强校验（含拒绝 `'K'` 抢占与降权即时踢断重连）、左下「被控记录」（在线态、相对时间、逐设备「允许控制/仅观看」与「撤权」）及右下「主控记录」（在线态、相对时间、「连接/断开」、「可控/仅观看」与「移除」）。
- **自动化验证（已通过）**：
  - `cargo fmt --all -- --check`、`cargo fmt --manifest-path examples/plugins/clim-remote/Cargo.toml -- --check`：通过
  - `cargo check --workspace`：通过（0 warning）
  - `cargo test --workspace`：**1108 通过、0 失败、26 忽略**（0 warning；新增 `sidebar_menu_mount_appears_on_enable_and_vanishes_on_disable_or_uninstall`）
  - `cargo test --locked --manifest-path plugin-sdk/Cargo.toml` & `clippy --all-targets -- -D warnings`：**16 通过**、0 warning
  - `cargo test --locked --manifest-path examples/plugins/clim-remote/Cargo.toml` & `clippy --all-targets -- -D warnings`：**30 通过**（新增 `set_read_only_persists_and_kicks_active_connections`、`add_with_host_id_updates_existing_and_clear_empties_store`、`server_enforces_read_only_and_blocks_takeover_for_device_or_global_policy`）、0 warning
  - `cargo check --locked --manifest-path examples/plugins/tap-code/Cargo.toml`：通过（0 warning）
  - `python plugin-sdk/plugin.py check/smoke/pack examples/plugins/clim-remote --output target/dist`：通过（`initialize / hostContext / ping / executeCommand / shutdown OK`）
  - 真实 3 进程跨进程 E2E（`e2e_remote_plugin_package_bridge_pair_terminal_and_revoke -- --ignored --nocapture`）：**2.80s 通过**
  - 宿主中立性扫描：`src/**/*.rs`、`src/*.rs`、`plugin-sdk/src/*.rs` 搜索 `"clim-remote"` 为 **0 命中**
- **发行产物（`target/dist/`）**：
  - `fardock.clim-remote-0.1.0-windows-x64.fdplug`（`2186011` bytes）：`SHA256=8558F598FED0B5B4145916847B83C5513D41ABA3CB311C4CF9F9CED32FAF052C`
  - `CLI-Manager_1.5.13_x64-setup.exe`（`14013037` bytes）：`SHA256=F50FC56B025291C23DFFF177B5865D103B7088398CAE1B51654CC24AFC30CF67`
  - `CLI-Manager-V1.5.13-Windows-x64-portable.zip`（`20389293` bytes）：`SHA256=27913EB6D2A4FA7B83CA1D3C74ECBC40B5F184C2A042A3B553C42B1123275757`
- **未验项**：实窗视觉检查（左侧栏底部/右侧轨/设置导航入口、四卡布局及浅深主题/窄窗、多台设备时的截断排版）、真实双机局域网联调与 macOS/Linux 实跑。

# Windows · 2026-12-30 · 双卡控制面板视觉与交互打磨（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`。向后兼容扩展 `ui.panel.rows.v1`（全部新字段 `#[serde(default, skip_serializing_if = ...)]`）：`DashboardRow` 新增 `copy_value` / `inline`（最多 4 项同区控件，允许内联行省略 `label`）；`PanelAction` 与 `Control::Input` 新增安全白名单 `icon`（`eye`/`eye-off`/`refresh`/`edit`/`folder`/`copy`）；`Control::Input` 新增 `value`、`note`、`beside`（同区右侧并列开关）、`masked`。同步更新 `examples/plugins/tap-code` 6 处字面量保持默认行为零变化。面板视觉对齐极简远程桌面风格：去左侧竖条、标题与说明置于卡片顶部、复制框内联 `切换 IP` / `修改端口` / `临时密码 ▾` / 眼睛 / 刷新 / 编辑图标、右侧 `仅观看` 并列于 `远端 IP 或域名` 标签行、底部通栏主「连接」按钮、已配对主机独立列于右侧下方；双卡 `Control::Input` 支持预填与回车/「确定」直接提交（不再弹重复确认框，按钮 `confirm`/`paste` 与项目选择授权不变）。
- **自动化验证（已通过）**：
  - `cargo fmt --all -- --check`：通过
  - `cargo check --workspace`：通过（0 warning）
  - `cargo test --workspace`：**1107 通过、0 失败、26 忽略**（0 warning；新增 `inline_and_beside_fields_validate_allowlists_and_uniqueness` 校验测试）
  - `cargo test --locked --manifest-path plugin-sdk/Cargo.toml` & `clippy --all-targets -- -D warnings`：**16 通过**、0 warning
  - `cargo test --locked --manifest-path examples/plugins/clim-remote/Cargo.toml` & `clippy --all-targets -- -D warnings`：**27 通过**、0 warning
  - `cargo check --locked --manifest-path examples/plugins/tap-code/Cargo.toml`：通过（0 warning）
  - `python plugin-sdk/plugin.py check/smoke/pack examples/plugins/clim-remote --output target/dist`：通过（`initialize / hostContext / ping / executeCommand / shutdown OK`）
  - 真实 3 进程跨进程 E2E（`e2e_remote_plugin_package_bridge_pair_terminal_and_revoke -- --ignored --nocapture`）：**2.76s 通过**（含 `copy_value` 热重绑校验与隐藏密码后仍可复制）
  - 宿主中立性扫描：`src/**/*.rs`、`src/*.rs`、`plugin-sdk/src/*.rs` 搜索 `"clim-remote"` 为 **0 命中**
- **发行产物（`target/dist/`）**：
  - `fardock.clim-remote-0.1.0-windows-x64.fdplug`（`2163322` bytes）：`SHA256=F731FBED9814E79F131D406B4E04F84579A07594081CEF5F7E59135AEDF14A36`
  - `CLI-Manager_1.5.13_x64-setup.exe`（`13970277` bytes）：`SHA256=DFA3173C0C6E4035D0CBEC639BBC4E79C7440AA5CDBBFF1392832EA4648B2E70`
  - `CLI-Manager-V1.5.13-Windows-x64-portable.zip`（`20334662` bytes）：`SHA256=542B570C96924D96416D49C49595A776FF9A823EDB71C827F5276CAC1465CCE5`
- **未验项**：新版双卡面板的实窗视觉截图（浅/深主题、窄窗、下拉展开位置、内联输入编辑态）、真实双机局域网联调与 macOS/Linux 实跑。

# Windows · 2026-12-30 · 局域网远程双卡直连与内嵌自启 Agent（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`。将 `clim-remote` 与通用面板（插件中立）改造为类似远程桌面的零门槛双卡体验：启动即自动拉起内置 TLS 1.3 监听（优先私有局域网 IPv4、默认 `7420`，回退 `127.0.0.1:7420`，绝不隐式绑定 `0.0.0.0` / `::`）；左卡「本桌面」展示高对比度 `IP:端口` 与密码复制框、网卡 IP 下拉切换、热修改端口（不断开既有 PTY）、临时随机 8 位 / 固定自定义密码切换与刷新、隐藏/显示/复制密码、可选配对二维码及原生 `workspace.all` 多选共享项目；右卡「远程桌面」支持 `IP[:端口]`（兼容 `clim-remote://pair/v1?...` URI）+ 连接密码（已配对可留空）+「仅观看」开关（`read_only` 只读挂载）+ 通栏主「连接」按钮及已配对主机状态列表。宿主仅做通用视觉增强（`dashboard.rs` 复制框与单主按钮通栏、`live.rs` 面板输入框描边背景、`TerminalOpenReq.read_only`）。
- **自动化验证（已通过）**：
  - `cargo fmt --all -- --check`（主仓、`plugin-sdk`、`examples/plugins/clim-remote` 三仓全通过）
  - `cargo check --workspace`：通过（0 warning）
  - `cargo test --workspace`：**1106 通过、0 失败、26 忽略**（0 warning）
  - `cargo test --locked --manifest-path plugin-sdk/Cargo.toml` & `clippy --all-targets -- -D warnings`：**16 通过**、0 warning
  - `cargo test --locked --manifest-path examples/plugins/clim-remote/Cargo.toml` & `clippy --all-targets -- -D warnings`：**27 通过**（新增网卡枚举与安全选项键、访问密码临时/固定/刷新/锁定、内嵌 Agent 自启/热重绑/密码切换、`normalize_addr` 与免 URI `IP:Port + 密码` + `read_only` 配对单测）、0 warning
  - `python plugin-sdk/plugin.py check/smoke/pack examples/plugins/clim-remote --output target/dist`：通过（`initialize / hostContext / ping / executeCommand / shutdown OK`）
  - 真实 3 进程跨进程 E2E（`plugins::tests::e2e_remote_plugin_package_bridge_pair_terminal_and_revoke -- --ignored --nocapture`，使用重打包 `.fdplug` 与 release `clim-remote.exe`）：**2.73s 通过**。覆盖：免 CLI 自启监听并通过宿主 `PanelSpec::valid()`（`IP:端口` 与密码行均为 `copy: true`）、`host.port` 热重绑新端口、`host.pw_mode=fixed` + `host.fixed_pw` + `host.refresh_pw`、免 64 位 URI 仅用 `remote.addr` + `remote.password` + `client.connect` TLS 1.3 mTLS 配对、`read_only=true` 单端只读挂载（`!writable`、`Reader`）、正常 `Writer`/`Reader` 与 `take_remote_control()` 抢占、`mention_paths` 正常与 `../outside` 拒绝、PNG 上传与拉取字节一致、`terminate_session`、`devices revoke` → `auth_revoked`、停止后 B 机无 `.jsonl` 落盘。
  - 宿主中立性扫描：`src/**/*.rs`、`src/*.rs`、`plugin-sdk/src/*.rs` 搜索 `"clim-remote"` 为 **0 命中**。
- **发行产物（`target/dist/`）**：
  - `fardock.clim-remote-0.1.0-windows-x64.fdplug`（`2161228` bytes）：`SHA256=0AA0AFFF0566A0D5DA3ADF3AC3BF25846F5B61E61698711A3C12896343C9CE2F`
  - `CLI-Manager_1.5.13_x64-setup.exe`（`13974611` bytes）：`SHA256=9B9CB484EBAAB2A104CDA0433A9EE62010C6954A857365929C380D98E89FC971`
  - `CLI-Manager-V1.5.13-Windows-x64-portable.zip`（`20302198` bytes）：`SHA256=E312D04B9BBFB2FA03987E5F53FFFABD7D506EF13123D40A3A7E8231210EC84`
- **未验项（需真实环境 / 人工确认）**：
  - 真实双机局域网联调（Windows ↔ Windows 桌面托管、Windows ↔ Linux 无头）及 macOS 编译与实跑。
  - 真实局域网 Wireshark 抓包复核（目前仅回环 TCP 原始字节零明文断言）。
  - 真实 Claude Code / Codex / Antigravity CLI 远端会话与 Hook 联动。
  - 新版双卡面板在浅/深主题及窄窗下的实窗视觉截图复核。
- **安全与回退**：未触碰既有脏文件 `CHANGELOG.md`、`src/settings/appearance.rs`、`src/settings/general.rs`；禁用/卸载插件即停止内嵌监听与桥接并释放 `RemoteLogBuffer`，不迁移 `workspace.json`（v11）。

# Windows · 2026-12-30 · 局域网远程插件协议与 clim-remote（TEMP）

- **范围**：分支 `feat/lan-remote-plugin`（提交 `17f1ad6c` 及本轮审计修复）。新增宿主插件中立协议 `remote.bridge.v1`、`remote.workspace.v1`、`terminal.provider.v2`、`remote.telemetry.v1`、`plugin-sdk/src/bridge.rs`、独立无头 Agent 与客户端示例插件 `examples/plugins/clim-remote`、远端项目树（工具快捷按钮 + 活跃会话挂接 + 二次确认终止）、远程对话模式与实时统计共享内存 `RemoteLogBuffer`（含 `@` 路径、历史、模型清单、临时附件上传与转录图片 `RemoteImageCache` 按需拉取）。
- **自动化验证（已通过）**：
  - `cargo fmt --all -- --check`：通过
  - `cargo check --workspace`：通过（0 warning）
  - `cargo test --workspace`：1106 通过、0 失败、25 忽略（0 warning；新增 `#[ignore]` 跨进程 `.fdplug` E2E 测试见下）
  - 真实跨进程 `.fdplug` 端到端自动化测试（`python plugin-sdk/plugin.py pack` 生成 2.1 MB `fardock.clim-remote-0.1.0-windows-x64.fdplug` + `clim-remote.exe` 4.98 MB release 单二进制）：`e2e_remote_plugin_package_bridge_pair_terminal_and_revoke` **2.50s 通过**。全程覆盖：开发者模式安装/启用/启动、Named Pipe `CLIM_REMOTE_BRIDGE` 建链、`LivePanel` 通过宿主 `PanelSpec::valid()`、`pair_uri` + `client.pair` TLS 1.3 mTLS 配对、`workspace.list_hosts` 在线与 `list_projects`、远端 ConPTY `cmd.exe` 回显、双端 `Reader`/`Writer` 与 `take_remote_control()` 原子抢占、`telemetry.mention_paths` 正常与 `../outside` 拒绝、`telemetry.upload_attachment` PNG + `telemetry.fetch_transcript_image` 字节一致、`workspace.terminate_session`、`devices revoke` 后客户端进入 `auth_revoked`、停止后 B 机存储无 `.jsonl` 落盘。该测试真实捕获并修复了撤销重连时 `agent.rs` 在 `yamux` 驱动循环内同步读写 `AuthRevoked` 导致死锁/EOF 的 bug（已改为 `tokio::spawn` 发送并 flush 后关闭）。
  - `python plugin-sdk/plugin.py check/smoke examples/plugins/clim-remote --command manage`：通过（`initialize / hostContext / ping / executeCommand / shutdown OK`）。
  - `cargo test --locked --manifest-path plugin-sdk/Cargo.toml` & `clippy --all-targets -D warnings`：16 通过、0 warning
  - `cargo test --locked --manifest-path examples/plugins/clim-remote/Cargo.toml` & `clippy --all-targets -D warnings`：23 通过（含回环 TCP 密文零明文泄漏检查、mTLS + yamux `STREAM_BULK` 上传/拉取/逃逸拒绝/退出清理、`STREAM_LOG_TAIL` 订阅、`512 KiB` 环缓冲增量/截断/2 MiB 突发、管理 IPC 优雅停机）、0 warning
  - 真实 `clim-remote.exe --agent` 回环 CLI 冒烟：缺 `--bind` 拒绝启动、离线 `pair`/`sessions` 非零退出；在线 `pair`（URI + 64 位指纹 + ASCII QR）、`projects add/list/remove`、`devices list`、`sessions list`、`hooks status`（默认零侵入）全部返回 0。
  - 审计核对：`src/` 与 `plugin-sdk/src/` 无 `"clim-remote"` 硬编码；修复 `RemoteHookSignal.parent` ↔ `native_parent` 别名对齐、PTY 自动注入 `CLIM_REMOTE_HOOK_CHANNEL` / `CLIM_REMOTE_ADMIN`、2 秒 `P` 进程态周期推送、重连滚屏截断横幅、`hooks status` 位置参数解析。
  - 工作区卫生：`CHANGELOG.md`、`src/settings/appearance.rs`、`src/settings/general.rs` 未触碰。
- **未验项（需真实环境 / 人工确认）**：
  - `AC-07` / `AC-35`：真实双机联调（Windows B ↔ Windows A 桌面托管、Windows B ↔ Linux A 无头）、macOS 编译与实跑。
  - `AC-13`：真实局域网 Wireshark 抓包复核（本轮仅完成回环 TCP 代理原始字节零明文断言）。
  - `AC-18` / `AC-20` / `AC-21` / `AC-23` / `AC-24` / `AC-25` / `AC-26` / `AC-27` / `AC-28` / `AC-29` / `AC-32` / `AC-33`：真实 Claude Code / Codex / Antigravity CLI 端到端远程会话、Hook 切换、断网盲打、双端抢占、168px 窄窗与深浅主题实窗目检。
- **禁用与回退（`AC-36`）**：停止/禁用/卸载远程插件即可撤销桥接端点并释放全部 `RemoteLogBuffer` 与临时内存缓存；远端项目不写入 `workspace.json`（仍为 v11）或 `open-tabs.dpapi`，切回主分支或旧版宿主无需迁移数据。

# Windows · 2026-12-31 · P2 Git、布局与对话（TEMP）

- 开发版构建、工作区 check 通过；工作区测试 1,165 通过、31 默认忽略。覆盖分页与变更保护、40 层路径、宽度读写及旧预览值、140 条历史与草稿恢复、附件满额、Markdown 超长提示。工作区 rustfmt 仍有既有差异，未全库格式化。
- 扩展屏、隔离工作区：项目栏从 248 拖到 612px，窗口从 1,500 缩到 930 再放大，保存值仍是 612。临时仓库 204 条带文件变化的提交，历史页 200 + 4，可前后翻页。首次验证发现分支变化的通知被日志遮住，改在面板内提示；复测保留原页，刷新后首条由 item-203 变为 item-202。
- Markdown 拆分解析、引用与渲染，Mermaid 拆分解析和绘制，导入及输入框测试独立；src 下 Rust 文件最长 1,848 行。本轮未验证真实 CLI 对话收发、英文界面或 macOS；未打包、发布或迁移真实配置。

# Windows · 2026-12-31 · P1 WSL 与上下文（TEMP）

- Windows 工作区 1160 通过、31 默认忽略。单跑 WSL 供应商配置和会话归档恢复 2 项通过。另在两个发行版分别执行真实盘符往返测试，对照 `wslpath`：Ubuntu-24.04 使用 /mnt/c，docker-desktop 使用 /mnt/host/c；未更改默认发行版或挂载。禁用挂载及缺少盘符使用合成数据验证。
- 覆盖日志显式窗口、同模型延续、切换模型、异常值和标注。第一次回归中的两项挂载用例缺少测试映射、一项 JSONL 用例换行写错，修正后全量通过。未做 macOS 实机或完整桌面交互验收。工作区 rustfmt 全量检查仍有既有格式差异，未批量改写。

# Windows · 2026-12-31 · P1 发行渠道（TEMP）

- 关于与网络 6 项通过：混合标签、分页、预览隔离、无匹配、限流、取消和地址限制。插件市场 Python 14 项通过；两份工作流 YAML 解析通过。默认及自定义预览仓库构建检查通过，非法仓库 URL 拒绝构建，恢复默认配置后复查通过。Clippy 通过（含既有警告）。未改线上变量、触发 Actions、签名或发布。

# Windows · 2026-12-31 · P0 升级兼容（TEMP）

- 安装脚本隔离回归通过。使用随机 QA 登记和临时目录，模拟带引号的原版路径、独立 GPUI 与旧 FarDock，检查原版程序、登记、右键命令不变；验证共享键的 GPUI 升级、无效标记拒绝、双 GPUI 冲突拒绝、保留数据卸载。没有在实际安装目录运行。
- Windows 工作区 1158 通过、30 默认忽略；其中另外单跑 WSL 供应商和 WSL 会话归档恢复两项通过。兼容测试覆盖 Home 优先级、旧备份双层文件头校验、两类会话备份目录、代理和 Hook 目标绑定、Codex 同身份决策与变更拒绝。
- Tap Code 插件 50 通过、8 忽略；市场 13 通过。隔离宿主验证同签名 0.12.2 → 0.12.3 保留私有数据；另用当前源码临时构建本地插件并验证面板载入、停用。不是新市场包发版验证。未操作用户内核、旧配置或签名私钥。
- cargo check、Clippy 通过（主工作区仍有警告）；本次 Rust 文件通过 rustfmt，工作区全量格式检查仍有其他文件的既有差异。未测 macOS、真实用户原位升级或交互式卸载。

# Windows · 2026-12-31 · 1.5.15 安装器独立 GPUI 标识与旧登记迁移

- Python 3.13 运行 `scripts/test-installer.py` 隔离测试通过：静态断言 GPUI `INSTALL_ID` 为 `CLI-Manager-GPUI` / `CLI-Manager-GPUI-Dev`（不占用 Tauri `Uninstall\CLI-Manager`）、常规安装/升级/卸载、旧 `FarDock` 登记无 `/D=` 自动识别并原位迁移、同目标旧 `FarDock` 右键菜单清理（非同目标保留）、旧 `FarDock` 登记直接卸载、迁移后仅含 `.fardock-install-data` 的删除数据卸载、早期 `CLI-Manager` 标记兼容与篡改标记拦截、双 GPUI 登记冲突与损坏登记拦截。所有测试注册表与文件均位于本次临时 QA 沙箱。
- 使用现有 `release` 二进制（`cargo build --locked --bin cli-manager --profile release`）在临时目录独立编译 release 与 `/DDEV` 两套 NSIS 安装包，release 包经 `packaging/verify.py` 完成 NSIS CRC 与载荷校验（release 临时包 SHA-256：`C2933A7D53BE4FAB0A8908D4865F585FD87580FE355BDFBB657DD3BA87244BE8`）。因用户仍打开着旧 `target/dist/CLI-Manager_1.5.15_x64-setup.exe`（PID 28280），`scripts/package.ps1 -Profile release` 覆盖输出文件受阻，未强行结束用户进程，待用户关闭原安装窗口后重新打包刷新 `target/dist`。
- 未在本机真实目录执行安装，未修改真实注册表、Tauri 安装或用户数据；未验证交互图形向导点击与 macOS。

# Windows + WSL Ubuntu 24.04 · 2026-12-31 · WSL 供应商绑定与会话归档

- Ubuntu 24.04 隔离验证项目绑定链：通过 FarDock 项目绑定分别选公司和 Relay 供应商，经 `LaunchProvider` 生成目标发行版专属 Codex profile；两次启动表名、端点、API key 环境变量都匹配选择，密钥不落入 profile 文件。当前 Codex `0.180.0` 在临时 `CODEX_HOME` 下执行 `codex --profile company exec --help` 成功；未发送模型请求、未读取或改动真实 Codex Home/密钥。
- WSL 隔离实测 4 项通过：内容变化后拒绝删除且保留文件；有目标时恢复拒绝覆盖；空目标时流式恢复并校验内容；父目录为符号链接时拒绝写入。归档→备份列表→检查→目标冲突→恢复→列表归类为已恢复的集成路径通过。另测备份句柄独占打开时仍能完成归档回滚恢复。
- 相关 Windows 单元测试：历史恢复 10 通过、2 项 WSL 实测默认忽略；供应商 72 通过、6 项环境/CLI 实测忽略。5 项 WSL 隔离实测在本机 Ubuntu 24.04 手动运行且通过，覆盖项目绑定、历史归档恢复、冲突拒绝、链接边界和回滚。
- `cargo check --workspace` 通过。工作区全量 rustfmt check 当前会报告多个其他文件的既有格式差异；本轮改动文件已用固定 1.100.1 rustfmt 格式化，`git diff --check` 通过。未构建发行安装包，未安装/重启应用，未触碰真实会话。

# Windows · 2026-12-30 · Tap Code 0.12.3

- 插件独立工作区格式、检查和 Clippy 通过；49 项通过，8 项默认忽略。单独运行其中的 `isolated_first_install_from_index`，用自维护仓库真实发布列表及对应 dev-0.0.7 ZIP 在临时目录校验、安装并确认没有自动启动。市场工具 13 项通过。
- 正式插件二进制通过隔离回环冒烟。另用仅重定向 Windows 用户目录定位的临时测试副本走面板 RPC，确认首屏只请求查询、离线与换源清除目标、重开需重新检测、确认后请求对应 kernel ZIP，安装后显示启动。用本地文件模拟宿主传输，未在真实 GPUI 窗口点击确认或更改现有服务。
- 已生成本地 Windows x64 测试包，未发布市场。

# Windows · 2026-12-30 · 1.5.14 插件安装和更新确认

- 工作区格式检查通过，1092 项测试通过、25 项默认忽略；另跑市场验签装载及运行中插件升级两项通过。首次把 TEMP 指向仓库内导致“非仓库目录”夹具被识别为子目录，恢复系统临时目录后全量复测通过。
- 隔离 Windows 桌面和独立数据目录：真实市场卡片检查更新，Tap Code 0.12.1 → 0.12.2，复核详情展开、取消后重开、Enter 不提交、确认后仍在列表，登记版本与启用状态正确。开发过程中另验 Esc、点空白和 × 取消及窄窗。新增授权分支由自动化测试覆盖，未在实窗打开未签名包或测试 macOS。
- 发行包通过 NSIS 和便携 ZIP 校验。安装包 SHA-256：`91420B0FA8D170CE4118CA18F6F93C3412A45A421B1A8D6183F51ECA736BC193`，便携包：`ADDAD67FEBA628240E4085D505F7647C48A3099F193D0CF6003E7707E49D17BF`。保留 1.5.13，不修改已安装实例。

# Windows · 2026-12-30 · Tap Code 0.12.2

- Windows x64 插件 48 项通过、7 项默认忽略，Clippy 无警告，市场工具 13 项通过。另跑隔离 Core dev-0.0.7 启停、会话保护、回退及模拟手机配对、撤权与项目接续。
- 隔离面板测试副本重定向用户目录，模拟失效 VPN 的进程监听与内核报告。验证仅本机提示、停服与运行中选择 WLAN、刷新和放弃、绑定原实例和端口的切换请求、地址变化拒绝旧操作。未更改真实网卡、开放局域网端口或实测手机连接。

# Windows · 2026-12-29 · 1.5.13 与 Tap Code 0.12.0

- Windows x64 工作区 1043 通过、25 忽略（find.rs 既有 8 项警告），SDK 13 通过、插件 44 通过及 7 忽略。覆盖空闲一键更新、旧宿主与忙碌回退、版本变化、跨线及降级、非升级授权拒绝、失败回调与重复请求。实窗检查发现停服时检查入口被收入菜单，改为与启动并列并补充布局断言。独立宿主测试完成插件装载、本地 ZIP 预览和 GitHub 检查，模拟手机和隔离 Core dev-0.0.7 联调通过。
- Windows Job 拒绝测试工作进程脱离（错误 5），测试夹具启用 TAP_QA_CONTAINED 留在原 Job，隔离回环实测在线暂存、摘要拒绝、切换、回退、模拟启动失败恢复及活跃会话阻断通过。未在用户电脑真实服务上执行更新，未验证 macOS 本机打包。发布工具测试 13 项通过。
- Windows 发行包经 NSIS CRC 与 ZIP 逐文件核验；安装包 SHA-256：`D80928F23443EA328A5E765F405A82411A41D779B5BB4C986A366A23E9BB9C5E`，便携包：`C54E0FC9BCEF544FA3B87C0854BDA93FAE063D473A34E6CF6859FEC947FBB02C`。上一版桌面 1.5.12 仍可用分步授权。

# Linux 编译机 · 2026-12-29 · @ 引用文件与粘贴长内容（TEMP）

- 先在真实终端里核对各 CLI 的行为。Claude Code 2.1.358：一次粘贴 3 行以内、约 700 字不加标记，4 行或 1000 字起加上 `<pasted_content>`；连着写入的几小段各算一次，不加标记。Claude Code 与 Codex 0.177.4：以「!」开头的粘贴会执行，前面有空格就不会。
- 离屏渲染真实工作区，运行真实的 Claude Code（本机假模型），再读它写下的记录：用「@」选的文件与文件夹都成为附件；问题在标记外面，300 行日志在里面，一行不少；手写的 6 行没有标记；名称带空格的文件夹可以进入与引用。
- 真实的 Antigravity CLI 1.6.4：引用加 60 行粘贴，一次发出。Codex 用替身核对写入的字节。
- 11 万个文件的项目：打「@」后随即列出，注明只列了一部分；写出文件夹后能找到没列到的文件。贴上 3000 行（361 KB）后每次刷新约 3.6 ms，修改前约 50 ms（都是未优化的测试版）。
- 深浅色、中英文、Esc 关闭后继续打字、没有匹配、贴上 `@scope/包名` 不弹清单、鼠标点选、小卡预览与展开。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 没有新增警告，rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：934 通过、20 失败、13 忽略，失败项与上游逐项相同。插件 SDK 13 项通过。
- 未验证：Windows 与 macOS 实窗、WSL 项目的读取速度。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-29 · 新对话切换模型与强度（TEMP）

- 启动画面取自真实的 Claude Code 2.1.358：官方模型、第三方模型（`apikey/gpt-6.3-astra`、`glm-5.2`）与 40 列的窄终端。
- 离屏渲染真实工作区，运行真实的 Claude Code（本机假模型）：新对话一句话没说就能切换强度与模型；等 14 秒、强度提示消失后仍显示正确；说过话之后以记录为准。另用替身核对了读不到启动画面时仍可切换。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 没有新增警告，rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：921 通过、20 失败、13 忽略，失败项与上游逐项相同。插件 SDK 13 项通过。
- 未验证：Windows 与 macOS 实窗、WSL、真实的第三方网关。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-29 · 恢复会话后切换模型与强度（TEMP）

- 用真实的 Claude Code 2.1.358、Codex 0.177.4 与 Antigravity CLI 1.6.4 走完整流程：产生会话，从历史会话页恢复，再在对话视图里切换（本机假模型；测试副本里直接启动 CLI，不经 PowerShell）。
- 复现：去掉结束标记的 Claude 会话，修复前第一次切换后一直是「工作中」，第二次被拒绝；修复后可连续切换。正常结束与中途关掉的会话，修复前后都能切换。
- 真实的 Claude Code 工作途中接受 `/effort` 与 `/model`；在「Switch model?」里选不换时写下 `Kept model as`，界面随之显示原来的模型。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 没有新增警告，rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：919 通过、20 失败、13 忽略，失败项与上游逐项相同。插件 SDK 13 项通过。
- 未验证：Windows 与 macOS 实窗、WSL、真实的第三方网关。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-29 · 对话模式的图片、输入框与快捷键（TEMP）

- 图片的记录格式取自真实程序：Codex 0.177.4 与 Claude Code 2.1.358（独立目录、本机假模型），以及 Antigravity CLI 1.6.4。Codex 夹在文字里的图片路径不会成为附件，单独粘贴才会；按主程序的发送方式试了两张图，含空格的路径也成功。
- 离屏渲染真实工作区核对了：三个 CLI 的消息图片、多图、小图、打不开的图、步骤里的图；大图翻看与关闭；小胶囊的换行、整颗删除、文件名；小卡的打开、关闭与移除；带图排队与编辑重发；排队与插队按钮；深浅色。Claude Code 与 Codex 用替身，Antigravity 用真实程序。
- 快捷键：两个标签用 Ctrl+← / → 来回切换，Ctrl+Home / End 与 PageUp 滚动对话，Ctrl+回车换行。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 没有新增警告，rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：916 通过、20 失败、13 忽略，失败项与上游 `abca691c` 逐项相同（上游 897 通过）。插件 SDK 13 项通过。
- 未验证：Windows 与 macOS 实窗、WSL。Windows 上 Codex 靠停顿判断粘贴结束，图片能否成为附件需实机确认；不成功时它收到的仍是路径，与原来一样。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-29 · 对话模式改为内置功能（TEMP）

- 对话模式不再由附带插件开启，开关与设置移到「设置 → 对话模式」。解析、显示与输入不变。
- 升级：用上一版程序生成装有 `cli-manager.conversation` 1.1.0 的数据目录，再用新版打开。改过的设置完整带过来并写入 `workspace.json`，插件的登记、文件与处理记录都已移除，内置主题不受影响；卸载过插件的保持关闭；再次启动结果不变。
- 离屏渲染真实工作区核对了：设置页中英文与深浅色、五个开关与保存、总开关关闭后立即回到终端、输入框的「排队 / 插队」与设置同步、终端右键菜单与命令面板切换、真实 Antigravity CLI 1.6.4 默认显示对话。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 没有新增警告，rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：897 通过、20 失败、13 忽略，失败项与上游 `006dcfae` 逐项相同。插件 SDK 13 项通过。
- 未验证：Windows 与 macOS 实窗、WSL、只读的第二个实例。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-29 · CLI 适配整理（TEMP）

- 只整理结构，不改功能：记录解析、画面识别、切换命令、输入历史与文件引用的写法移到 `src/cli/`。对话视图、历史正文与子代理面板改用同一套读法。
- 新旧对照：在测试副本中同时编入整理前的程序，输入同一批随机组合的内容，逐字段比较结果。约 36.9 万行完整记录中，三个 CLI 的对话、两个 CLI 的历史正文与子代理面板没有差异；18 万次画面识别没有差异。另有约 5.4 万行故意弄坏的记录，差异只出现在 CLI 不会写出的内容上，例如 `type` 变成数组、角色与行类型矛盾。
- 对照中发现并修正了两处整理时引入的差异，都在子代理面板：思考内容含 `;base64,` 时被误藏；Codex 的压缩记录多显示一条加密内容。
- 速度（未优化的测试版，每种约 6–10 MB 记录）：历史正文快 2–3%，对话慢 5–16%。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 与上游 `006dcfae` 逐条比对没有新增警告；rustfmt 通过。
- Linux 测试版（仅编译机副本加垫片）：合并上游 `006dcfae` 后 894 通过、20 失败、13 忽略。上游同环境 889 通过，逐项对比是同样的 20 项失败。插件 SDK 13 项通过。新旧对照在合并前完成，上游这次没有改动对话视图与这几处解析。
- 离屏渲染真实工作区，用真实的 Antigravity CLI 1.6.4 与另外两个 CLI 的替身核对了：发送、排队与插队、翻看历史、模型清单与面板、强度滑杆与选择菜单、确认、改跑其他 CLI 后退回终端。
- 未验证：Windows 与 macOS 实窗、WSL。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Windows · 2026-12-29 · 合并 1.5.12 与输入框、断行链接修复（TEMP）

- 合并远端 32 个提交。`src/find.rs` 的远端改动只有换行格式，且对应代码已由 `src/find/line.rs` 取代，保留本地版本；更新记录与验证记录保留双方内容。
- 合并后格式检查通过，编译 0 警告，完整测试 1052 通过、25 忽略，Clippy 0 错误。GitNexus 对比远端为 critical，原因是共用输入框涉及的文件较多。
- 用户已在合并前的版本确认两项修复有效；合并后的程序未再做实窗验证。

---

# Windows · 2026-12-29 · 输入框鼠标选字（TEMP）

- 原因：表单输入框把「正在拖动」存在渲染函数的局部变量里，按下后重绘即丢失；共用的 `line_field` 只声明了拖动变量，没有接鼠标事件，编译时的 8 条警告也来自这里。现在光标、选区和拖动状态随输入内容保存，各输入框共用 `src/find/line.rs`。
- `cargo fmt --all --check` 通过；`cargo build` 0 警告；完整测试 965 通过、22 忽略；Clippy 0 错误，仍有一些旧警告，本次改过的文件中只有 `session_history/report.rs` 有。
- 实窗（独立 `FARDOCK_HOME`、合成项目，模拟鼠标消息）通过：项目表单名称、路径、CLI 参数；快捷键、模板、供应商、价格、终端配色、插件、文件和命令面板的输入框；供应商地址与密钥、代理主机、目录行内命名；通知目标的名称和多行框。项目表单另测了反向拖选、拖出框外、长路径滚动、双击选词和选中后输入替换。
- 未做实窗：Git 搜索与提交、会话历史与报告、终端查找栏、标签改名、Hook 路径、密钥名称、对话输入框、中文输入法组字、剪贴板复制。
- 测试实例的 `USERPROFILE` 对 `dirs::home_dir()` 无效，打开历史页时读取了本机真实会话目录；索引只写入隔离目录，未发现真实配置文件被修改。以后不能只靠该变量隔离历史数据。
- 测试实例偶尔提示配置保存失败（os error 32），原因未查明。

---

# Windows · 2026-12-29 · 终端断行链接（TEMP）

- 取代 2026-12-22「不猜测应用硬换行」的规则。Claude Code 2.1.358 写满最后一列后换行并缩进；Codex 0.180.0 在 `-`、`/` 后提前断行，超长网址另由终端软换行。以隔离配置目录和合成会话经 ConPTY 抓取两者输出（未请求模型、未用真实账号），这两份输出的网址都带 OSC 8，文件路径没有。
- 将 Claude 101 / 83 列、Codex 101 列的原始字节回放给新代码，保留和去掉 OSC 8 各一遍，抽查的断行网址和路径均得到完整目标。临时回放用例未入库，断行样例已写成单测；另覆盖独立行不拼接、宽字符留空、单行路径回退。
- 完整工作区测试 960 通过、22 忽略；Clippy 0 错误，本次文件无警告。
- 实窗（隔离数据目录，CMD 输出按两种 CLI 方式断行、不带 OSC 8 的内容）：旧程序重现问题，断行网址和绝对路径只有首行有下划线，第二行无反应。新程序中网址、绝对路径、相对路径各两行，悬停均同时标出两行并跳过缩进。Ctrl + 单击两行网址，浏览器都向本机测试端口请求了完整地址；四处文件路径都在编辑器打开正确文件并定位第 3 行；普通单击不跳转。按键和指针事件定向派发，未在真实账号会话中点击，未在 Mac / WSL 实测。
- 限制：网址恰好在行尾结束、下一行又是缩进正文时可能误拼；输出后改变窗口宽度、表格边框内的断行不支持。

---

# Windows · 2026-12-29 · 1.5.12 合并版重新打包

- 从相同源码树（`71c1415` / `27e26ac`）构建，补齐 9 个 RaTeX 0.1.16 依赖缺失的 MIT 声明。逐项核对官方提交 `9085bdd` 的许可正文，名称、版本或仓库不匹配时仍拒绝。未实测 macOS 打包。
- Windows x64 Release 编译 3 分 37 秒，打包约 37 秒。隔离安装脚本通过；替换同版本旧包后复核 NSIS CRC、版本及 ZIP 内程序、第三方声明和市场配置。隔离桌面从便携包启动，检查主题商店入口及「供应商 → 路由 → Codex」队列回显并退出，未操作实际安装或用户数据。
- 安装包 SHA-256：`BE1DB28D4A92F4263524BB5B0E53A6C2162D7538BAD550BDC3551C0BF288DCBC`；便携包 SHA-256：`51505F02CB10A844C96AA0BF9A4B4690FF4CAFE156D1AEDD2FD7A509F7AF48BD`。

# Windows · 2026-12-29 · 合并对话模式、主题和 Git 差异与 1.5.12 供应商功能

- 合并 `6572149` 和 `ed0ea28`。同时保留编辑器折行接口与高亮模块的可见性；Cargo 重新区分依赖图中两个同名的 thiserror 版本，未升级版本。下方路由验收记录对应合并前的构建，合并版校验值见上方。
- `cargo fmt --all -- --check` 和 `cargo check --workspace --locked` 通过（远端 find.rs 有 8 项未使用导入或变量警告）。首次全量并发测试有一项终端退出与临时文件清理断言超时；不修改用例，单独复测通过，`cargo test --workspace --locked -- --test-threads=4` 复测 1043 通过、25 忽略。另单独运行两项原生 CLI 中转用例，Codex、Claude Code 均通过。未在本机验证 macOS。

# Windows · 2026-12-29 · 1.5.12 路由队列与本机中转

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo test --workspace --locked`（875 通过、25 忽略）、全目标 Clippy（8 条既有警告）通过。回环验证覆盖认证、接口白名单、模型及角色映射、请求头隔离、重定向、429 切换、重试上限、冷却与探测、流中断不重放、地址变化拒绝、关闭及 WSL 分支不启用。首次 Windows 测试夹具继承了非阻塞模式，改为阻塞读取并设超时后通过。
- 单独运行 `cargo test --locked --bin cli-manager -- provider::relay::tests::real_ --ignored --test-threads=1`，两项通过。临时 Home、合成密钥与回环服务，经真实 ConPTY 分别运行 Codex exec 和 Claude Code --bare -p，核对主端 429 后备用端收到独立凭据，CLI 显示备用端的 SSE 回复。未访问真实供应商；未验证 macOS、线上代理、真实账单和所有 CLI 版本。
- 隔离桌面中文深色实窗操作入队、换序、修改重试次数、取消和确认自动模式；正式构建英文浅色窄窗重启后队列及参数保留，关闭后切换手动模式，检查目录序号。未操作用户安装版。旧工作区默认关闭；回退先关闭中转并结束相应终端，再使用 1.5.11。应用级全局配置若有修改应先在新版单独还原。
- 既有 HTTP 工具不提供双向流式转发，新增 Hyper、Tokio、Reqwest/Rustls 和流适配依赖。锁文件保留原依赖版本。Windows release 构建 1 分 51 秒，复用产物打包约 22 秒，正式安装包与便携包通过版本、许可和内容校验。另用 `scripts/test-installer.py` 隔离回归安装、升级、快捷方式、卸载保留数据；发行目录保留 1.5.11 和 1.5.12。

# Windows · 2026-12-29 · 1.5.12 供应商目录与 CLI Home

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo build --locked --bin cli-manager`、`cargo test --workspace --locked`（867 通过，23 忽略）、`cargo clippy --workspace --all-targets --locked` 完成，8 条既有警告位于未改动文件。导入与全局配置定向测试 17 项通过，覆盖来源变更、歧义密钥、认证冲突、链接、并发、中断、第二个文件写入失败和损坏备份。
- Windows 隔离桌面，合成 SQLite、工作区与两套临时 Home。中文深色实窗从系统选取文件到勾选供应商、通用配置和密钥、HTTP 确认，核对工作区无测试密钥明文。Codex 预览后外部编辑阻止应用；重新预览确认写入、刷新当前标识、核对停用与删除保护，从卡片再次检查无差异。重启还原后保留应用前的外部注释并移除新建的 auth.json。Claude Code 从详情应用，复核无关环境字段保留。英文浅色窄窗复查目录标识、CLI Home、还原差异和 Esc 取消。
- 导入只新增所选内容，不迁移历史数据。全局应用在同一 Home 按工具保留上一次加密备份；用「还原上次备份」回退，不覆盖外部编辑。逐文件替换不保证其他进程同时看到两份新文件。未测试 macOS、真实账号或在线请求，未操作用户安装版或真实配置。

# Windows · 2026-12-29 · 1.5.12 供应商通用配置

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo build --locked --bin cli-manager`、`cargo test --workspace --locked`（850 通过、23 忽略）及全目标 Clippy 检查通过，8 项既有警告均在未改动文件。新增测试覆盖草稿与输入焦点、折行和块折叠、上下移动、空内容、非对象 JSON、错误 TOML、敏感值拦截、写入回执失败回滚与重试。
- 独立 Windows 桌面、合成配置和隔离 Home：中文深色实窗内编辑、折叠、搜索、打开详情返回、刷新取消、校验保存，复核工作区文件及重启后内容。Claude 错误 JSON 禁止保存，切换前确认放弃；Codex 错误 TOML 定位到行。英文浅色复测窄窗、长行注释续行着色、内外滚动和供应商列表。
- 写失败用单测注入回执，未模拟真实磁盘故障。折叠按常见 TOML 表头与多行 JSON 块识别，不等同完整 Monaco 语法树。未测试 macOS、中文输入法组字或真实账号。无数据迁移，不操作已安装程序及全局 CLI 配置。

# Windows · 2026-12-29 · 1.5.11 Codex 项目续聊

- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo test --workspace --locked`（845 通过、23 忽略）及 Clippy 全目标检查通过，8 项既有警告在未改动文件中。合成用例覆盖同一旧表名切两套地址及密钥、参数误识别、错误目录、子代理、记录缺失、同名令牌遮蔽和异址/项目认证冲突。
- Windows ConPTY 4 项（含 2 项默认忽略）通过：隔离 Home，真实 Codex 读取合成历史；全局默认、原线程表名及绑定表名不同，恢复后 180 行内容顺序正确，回滚 170 行。未向供应商发请求，不代表线上鉴权或聊天成功。未在 macOS、WSL 实测。
- release 安装包 CRC 和便携包内容比对通过，`scripts/test-installer.py` 隔离 NSIS 替身验证安装、更新、卸载与数据保留。工作区格式不变；如另行改过供应商表名，降级前先退出并还原相应备份。

# Windows · 2026-12-28 · Tap Code 插件 0.11.1

- 插件测试 42 通过、7 忽略，格式检查通过。使用合入官方 676 的 Windows x64 内核与插件发行版隔离联调，覆盖回环验证、模拟手机配对和撤权、项目登记、更新来源、插件退出后历史续聊。未操作真实服务或手机。

# Linux 编译机 · 2026-12-29 · 对话模式：拖动切换思考强度（TEMP）

- 起因是 Windows 实机反馈：刚打开时误报「已退出」；全屏时两侧太空；希望像 Tap Code 那样拖动调思考强度，且不用二次确认。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 通过，与上游 `80034931` 逐条比对没有新增警告；rustfmt 只有上游的 `src/find.rs` 未通过。
- Linux 测试版（仅编译机副本加垫片）：合并上游 `80034931` 后 874 通过、20 失败、13 忽略。上游同环境 819 通过，逐项对比是同样的 20 项失败，没有新增失败。插件 SDK 13 项通过。合并后重新离屏核对了 Codex、Claude Code、Antigravity CLI 与改跑其他 CLI 的主要流程。
- Windows：提交者在实机上试用了合并上游之前的版本，途中反馈的问题修正后已确认通过。合并上游后的版本未在 Windows 复测；上游这几个提交没有改动对话视图的程序。
- 真实 CLI：在临时配置目录中运行 Codex 0.177.4 与 Claude Code 2.1.358，服务地址指向本机空端口，不用账户和额度。以粘贴方式发送，Codex 接受 `/model --reasoning=high` 与 `/model gpt-6-luna`，Claude Code 接受 `/effort low` 与 `/model sonnet`，画面随即显示新值。两者的模型与强度菜单画面收作解析测试的样本。
- Windows 实机录像发现：换到 Max、Ultra 后模型与强度消失，Ultra 下误报没有输入行，换到 Persistent 后不再出现。用真实 Codex 0.177.4 每 0.25 秒取一次画面，确认前两档会用约两秒的动画盖住状态行，Ultra 的输入行符号由 `›` 变为 `»`。修正后用替身 CLI 重现同样的画面，核对了拖到 Max 与 Ultra、动画中打开面板与发送消息、选择 Persistent、启动时就是 Ultra，以及 Codex 自己的强度菜单。
- 离屏渲染真实工作区，配合真实 PTY 与替身 CLI，核对了：拖动、点一下、拖出滑杆外松手、方向键停下后切换、停下前按 Esc 取消、工作途中拖动会退回并提示；从清单换模型；Codex 自己的强度菜单松手即生效；CLI 延迟 4 秒与 6 秒启动，期间写好的消息在准备好后发出；1920 与 1180 宽的窗口；深浅色与英文界面。
- 上下键：先在真实 CLI 里放入样本历史，确认 Codex 0.177.4 列出所有项目的、Claude Code 2.1.358 只列当前项目的，再照此实现。离屏核对了刚打开就能翻、多行、翻到头、回到草稿，以及和刚发出的消息衔接。
- 排队与插队：真实的 Codex 0.177.4、Claude Code 2.1.358 与 Antigravity CLI 1.6.4 分别接本机假模型跑一轮，在工具运行时送入第二句。前两者在工具结束后的下一次请求里带上了它，没有另起一轮；按 Esc 会中断并立即发出，两句时 Codex 合并成一句；都没有残留在输入行。Antigravity CLI 要等整轮结束，因此只保留排队；它此时底部的提示会变，已改为仍算工作中。离屏用替身 CLI 核对了两种方式、Ctrl+回车、点按切换并写入插件设置、单条插队、停止，以及浅色英文窄窗口。
- 外框配色：关闭「工作台跟随主题」后，核对了浅色与深色下显示对话、切回终端、启动第一帧、不支持的 CLI，以及停用插件时的标签栏、信息栏与右侧工具栏。
- 状态胶囊：先重现了实机截图中的情况（推到一半时窗口切到后台，用时留在原处），修正后在后台移动与回到前台时都跟着胶囊。
- 识别 CLI：测试副本打开 Linux 上的进程检查，在同一个 PTY 里依次运行名称为 `codex`、`node`、`grok` 的替身。核对了改跑 Grok、改跑 Node 承载的程序、一直没有启动、Codex 重新启动后自动恢复、在终端打过字后只提示不切换，以及不支持的 CLI。换程序期间发送消息和拖动强度，PTY 都没有收到任何内容。Windows 的进程查询与 WSL 未实测。
- 未验证：macOS、WSL，以及第三方供应商自带的模型目录写法不同时的显示。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-28 · 对话模式支持 Antigravity CLI（TEMP）

- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 通过，只有 8 条已有警告；rustfmt 通过。未在 Windows 或 macOS 实窗运行。
- Linux 测试版（仅编译机副本加垫片）：794 通过、20 失败、13 忽略，失败的仍是之前记录的同样 20 项。
- 使用真实的 Antigravity CLI 1.6.4，配合本机回环上的假模型，隔离主目录，不用账户和额度。离屏渲染真实工作区，不装 Hook，核对了：首句后找到会话；计划、读取、编辑、命令与后台任务的显示；修改文件、执行命令和信任目录的确认；单选、多选与自己填写回答；切换模型与思考强度；切换审批模式；排队、中断、`/compact`、`/clear`；图片成为附件；退出；深浅色、中英文与窄窗口；蜂后的散步、推胶囊、提醒与睡觉。
- 用替身 CLI 回归了 Claude Code 的运行状态与 Codex 的选择菜单。替身把 `/clear`、`/new` 写进原记录，确认没有换会话时会退回原内容。
- 对话模式插件 1.1.0 由插件仓库源码打包，两次结果逐字节一致，SHA-256 见 `assets/README.md`。
- 未验证：真实 Gemini 模型的回复、Windows 上的 Antigravity CLI（尤其是图片附件，ConPTY 可能合并粘贴）、WSL、真实 Claude Code 与 Codex 的 `/clear`、`/new`。没装 Hook 时，只有图片没有文字的首句找不到会话，要到下一句。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-28 · 对话模式改进（TEMP）

- 起因是 Windows 实机反馈：Codex 0.177.3 未关联到会话，对话页空白；动画卡顿；看不到模型与思考强度。
- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 通过，本次改动的文件无警告；rustfmt 通过。未在 Windows 或 macOS 实窗复测。
- Linux 测试版（仅编译机副本加垫片）：781 通过、20 失败、13 忽略。未改动的 `d4a62274` 同环境 706 通过，逐项对比是同样的 20 项失败，没有新增失败。
- 离屏渲染真实工作区，配合真实 PTY 与替身 CLI，不装 Hook：Codex 首句后显示对话，启动画面即显示模型、强度与上下文；Claude 分别用进程登记和提问比对找到记录；点模型发出 `/model`。同时回归了发送、排队、中断、权限选择、图片、退出、关闭小宠物与切回终端。
- 帧开销：优化构建整窗排版与绘制每帧约 0.8 ms（EPYC 9275F），动画开启前后无差别。推动胶囊时 120 次刷新画 120 帧，每帧位移不超过 0.31 点；站着不动时 120 次刷新画 8 帧。未含显卡提交与真实显示器节奏。
- 默认显示对话：分别核对了没装 Hook、插件登记还没读完就已打开终端、WSL 标记的会话、关闭「默认显示对话」四种启动。前三种全程没有露出终端画面，最后一种仍默认终端。WSL 只用标记模拟，未在真实发行版中运行。改后重跑全部测试与 Clippy，结果同上。
- 发出 `/clear`、`/new` 后清空对话：新旧会话的判断有单元测试；替身 CLI 没有换会话时，会退回显示原内容。改后全部测试 781 通过、同样的 20 项失败，Clippy 无新增警告。真实 Claude Code 与 Codex 未验证。
- 未验证：真实 Codex / Claude Code 会话的自动查找、Windows 上的实际流畅度、同目录多个终端同时发出相同内容（仅单元测试）。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Windows · 2026-12-28 · 远程合并、回答预览共存与恢复修改复验（TEMP）

- 合并 `origin/clim-gpui` 的主题商店、对话模式与 Tap Code 更新；保留回答预览专用 renderer、回答元数据和依赖。发现切至对话视图时隐藏预览仍轮询，现暂停读取及异步结果应用，保留面板选择与滚动状态；对话 Codex 路径测试改为按原生路径断言，修正 Windows fixture 的分隔符假设。
- 恢复合并前单独 stash 的 8 个文件修改；`src/files/lexer.rs` 冲突保留远程主题调色接线和本地可见性/类型调整。原 stash 保留作备份。未读取 `.alma/` 用户数据。
- Windows：`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo build --locked --bin cli-manager` 通过；完整工作区测试 956 passed、22 ignored；Clippy 0 错误、22 条警告（其中恢复的 `src/find.rs` 编辑引入若干未用事件/import 变量，仍待清理）。插件 SDK 13 项、插件商店 13 项通过；后者使用临时 uv 环境安装 `cryptography`，未写入项目依赖。
- GitNexus 合并变更分析报告 281 个变更符号、63 个受影响符号，整体 risk=CRITICAL；`key_down`、插件菜单、设置和终端相关流程需按大范围远程合并看待。预览 `refresh_answers` 影响为 LOW，直接影响 Answer_panel 流程。无未解决冲突；真实 GUI 实窗、浅深主题和窄窗验收仍未完成；未推送。

---

# Windows · 2026-12-28 · 回答预览 Markdown 与状态续验（TEMP）

- 续做 selector/lifecycle 后验证：`cargo fmt --all -- --check` 通过；回答预览定向测试 45 项通过；`cargo check --workspace` 通过；完整 `cargo test --workspace -- --test-threads=4` 为 896 passed、22 ignored。新增覆盖选择器展开和选中项请求滚动、关闭时释放回答正文并按来源保留 key、刷新读取失败保留旧回答及后续恢复。用户随后在本地窗口试用，反馈回答列表观感“还可以，可以了”，仅接受当前列表视觉，不替代完整格式、滚动、主题或窄窗验收。全目标 Clippy 0 错误、14 警告；`git diff --check` 在本轮回答预览、终端视图及相关文档路径通过；此前混合工作区全路径以状态 2 退出，仅提示 CRLF/LF 转换，故不报告全工作区 clean。
- 新增代码高亮模块以 syntect/two-face 离线语法、终端 palette、16 项/512 KiB 线程内缓存，以及总输入 64 KiB、单行 4 KiB、1024 行等预算；支持常见 Rust/JS/TS/JSX/TSX/JSON/shell/CSS/diff/Markdown，未知语言回退普通文本。two-face bundle 不含 PowerShell，当前使用有限 scanner，不等价完整 parser。单次正则/冷语法集加载无法硬中断，需实窗测首屏延迟。
- RaTeX 行内/块级渲染、异步 Asset 与带定界符 TeX fallback 已接入；公式资源限额和分数、根式、求和、矩阵有测试。PNG 通道在 GPUI `RenderImage` 前转成 BGRA，自动化断言通过。KaTeX 字体源自 ratex-katex-fonts 0.1.16，已将 SIL OFL 1.1 正文、字体来源和内嵌 copyright notices 加入 `assets/THIRD-PARTY.txt`。
- 修复迟到旧来源轮询可能无条件清空新面板：清理时再验证 source 和 lifecycle token。刷新时按稳定 key 保留已选回答，内容更新不再仅因正文变化而丢选择/重置 scroll；预览 43 项通过；键盘选择列表已添加 `ScrollHandle::scroll_to_item`，格式检查和工作区编译通过。最终复跑 `cargo test --workspace -- --test-threads=4` 通过：894 passed、22 ignored。
- 隔离实窗 harness 使用 Codex-only 合成项目，并为 11 种额外历史 adapter 显式禁用来源；按固定 HWND 核验 PID/EXE，阻止锁屏/最小化窗口操作。此前 PID 4436 的 Mica 截图画面实际属于被遮挡的后方应用，仅有一次定向 HWND 点击，未使用全局输入；随后停止该实例并清理合成数据。后续启动实例未成为前台，harness 在交互/截图前安全退出。经核对 PID 已停止且 GUID 隔离根目录位于仓库 `.codex` 下，已删除该确切合成根目录。未激活其它应用或解锁，未读取/修改真实 CLI 历史。故真实窗口截图/交互仍未验收：深浅主题、窄窗、链接点击、选择器可见滚动、字号、表格与代码均未通过实窗核验。
- 参照为 `F:\github\CLI-Manager` 的 `f7dcaa76` Git 对象；本轮未修改参照工作树。公式、标题锚点、主题高亮和源消息元数据已有实现/单测，但完整 GFM/Prism 等价及真实窗口表现未验；受用户要求，单独对齐清单与本地 QA harness 已删除，后续状态以本文件与 `docs/功能清单.md` 为准。
- 未新增持久化格式、不迁移历史；本轮已添加依赖。回答预览提交与 Git diff 任务提交均未推送；远程现有主题商店和对话模式提交仍需合并验证，不能把旧分支状态报告为最终交付。

# Linux 编译机 · 2026-12-28 · 主题商店与 Claude 主题（TEMP）

- 交叉检查：`x86_64-pc-windows-msvc` 全目标 Clippy 通过，只有 8 条已有警告；rustfmt 通过。未生成 Windows 程序，未在 Windows 或 macOS 实窗运行。
- Linux 测试版（仅编译机副本加垫片）：763 通过、20 失败、13 忽略。未改动的 `d4a62274` 同环境 706 通过，逐项对比是同样的 20 项失败，没有新增失败。插件 SDK 与 `plugin-store` 各 13 项通过。
- 内嵌的两个插件包由插件仓库源码重新打包后逐字节一致，也能由 `store.py build --target universal` 构建，SHA-256 见 `assets/README.md`。
- 移植核对：用改动前的程序导出 24 套配色的 19 个界面颜色与终端 16 色，再用改动后的程序导出，两份文件逐字节一致。
- 离屏渲染真实工作区，配合真实 PTY 与替身 CLI。核对了首次启动默认 Claude（浅色、深色）、点选切换、停用与重新启用内置主题包、安装只写三个颜色的第三方主题包、所选主题不可用时退回 Claude 并在恢复后还原、旧工作区保留原配色与外框、终端跟随主题、文件编辑器、实时统计面板、窄窗英文设置页、「管理」与「获取更多主题」入口。
- 未验证：真实 Windows 窗口、市场里在线安装主题包（测试环境不支持在线目录）、真实 Claude Code 在浅色终端下的显示、降级回旧版。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Linux 编译机 · 2026-12-28 · 对话模式插件（TEMP）

- 交叉检查：`x86_64-pc-windows-msvc` 的 `cargo check` 与全目标 Clippy 通过，本次改动的文件无警告；rustfmt 通过。未生成 Windows 程序，未在 Windows 或 macOS 实窗运行。
- Linux 测试版（仅编译机副本加垫片）：757 通过、20 失败、13 忽略。未改动的 `d4a62274` 同环境 706 通过、同样 20 项失败，都是宿主不支持 Linux 的部分，没有新增失败。插件 SDK 12 项通过。
- 离屏渲染真实工作区，配合真实 PTY、替身 CLI 与 Claude 格式记录。插件由首次启动自动装好并启用。核对了深浅色、窄窗英文、多行发送、编号清单、排队与中断、图片附件、权限选择、提问跳转、任务清单、成果卡、CLI 退出、停用插件、关闭小宠物、未关联时留在终端、记录延迟 2.5 秒才出现、三个子代理。
- 小宠物的 Codex 图案只在未关联的页面看过。深度睡眠后不再重画由单元测试覆盖，未测量真实显卡与电量占用。
- 未验证：真实 Claude Code / Codex、ConPTY、系统输入法、WSL、Windows 上发送前的进程核对。GitNexus 索引不存在，影响范围改用源码与全文搜索核对。

# Windows · 2026-12-28 · 桌面插件交互与 Tap Code 0.11.0

- 最终工作区测试（2 线程）770 通过、19 忽略、0 失败。
- 宿主 fmt、check 通过，插件相关 68 通过、7 忽略；Clippy 完成，7 条已有警告在编辑器、历史和侧栏。Tap Code 41 通过、7 忽略，插件 Clippy 与格式检查通过；独立测试内核联调覆盖目录登记、配对与撤权、来源切换、本地包预览与异常摘要。未更改用户安装、连接、内核或授权。
- 同版 1.5.10 安装器 CRC、便携包载荷校验通过，安装器 SHA-256 前缀 `6524ECB8`。用最终便携程序和签名插件在隔离桌面检查来源菜单、启动与卸载确认并取消；在开发包另测外部点击、End、Esc 及本地安装面板。未执行真实内核升级、回退或卸载。
- 个人仓库插件源 `1f468f8`，[审核 52247950602](https://github.com/GAMPA228/FarDock/actions/runs/52247950602) Windows 与通用构建通过，发布时两个 macOS SDK 任务排队，未将整条工作流记为通过。仅本次经用户批准按 Windows 结果和本机验签发布，未改工作流。发行工具 13 项通过，核对本地与 CI 声明、本地显式 Windows 目标的程序哈希，签名目录加载及 0.10.0 → 0.11.0 数据保留升级通过。独立市场索引 11001 和插件快照回读一致，桌面真实联网下载并验签 0.11.0 通过。

# Windows · 2026-12-28 · 1.5.10 官方市场公钥修复

- 对比之前可用版本、故障版本与本机公开发行公钥，确认故障二进制缺失公钥。新打包检查拒绝该旧二进制。未设置公钥环境变量时重新构建，安装包 CRC 和便携包三项载荷比对通过；新安装包 SHA-256 前缀 `351C0F6F`。
- 格式、工作区检查通过。插件测试 67 通过、7 忽略；新增离线用例验证原签名清单与篡改拒绝。另单独运行线上目录及包下载验签用例，通过并确认 Tap Code 0.10.0。测试样本仅含已发布插件清单与公开签名，无私钥、插件可执行文件或用户数据。
- 用新便携包在隔离桌面加载上一轮验收的插件安装记录，未启用的插件显示「已禁用」而非「已阻止」，点击「检查更新」返回「已是最新」。未在真实安装目录升级、启动内核或测试 macOS。

# Windows · 2026-12-28 · 插件状态栏提示

- 格式、工作区检查通过；插件测试 66 通过、7 忽略。覆盖中英文、关闭与开启两种状态、禁用提示。1.5.10 release 安装包与便携包通过打包脚本校验。
- 隔离桌面使用采用 Tap Code 显示名称与命令标题的声明式测试插件。首次实测发现右键菜单被提示遮挡，修正后复测悬停两行文案、右键菜单无遮挡、Esc 关闭、左键切换状态成功。未连接真实内核，未安装到用户目录，未测 macOS。

# Windows · 2026-12-28 · 费用与用量统计重启预览（TEMP）

- Windows x64 独立 `FARDOCK_HOME`，合成 Codex 日志。原开发版已有加密缓存时向一份日志追加大量工具输出，重启仍显示 0 / 534。新版测试前新增一份日志，直接打开统计，先显示 534 个会话、587.4K Token、$1.202，复核后更新为 535 个会话、588.5K Token、$1.204。中文浅色实窗在历史页扫描中切到统计，概览与请求日志可查看，移走一份日志后从 535 更新到 534。无变化再次重启，两份缓存修改时间保持不变。英文深色实窗检查首次扫描和移走日志后的重启结果。
- `cargo test benchmark_history_report -- --ignored --nocapture` 未优化构建，不含渲染。512 个小文件共 4,378,112 字节，两次从磁盘恢复统计各用 30.0 / 29.3 ms。4 个较大文件共 34,022,356 字节，用时 2.5 / 1.9 ms。计时用例在预览后继续跑完整索引复核和汇总，单独核对请求数与 Token。
- `cargo fmt --all -- --check`、`cargo check --workspace`、开发构建通过，`cargo test --workspace -- --test-threads=4` 共 837 通过、22 忽略，Clippy 全目标检查保留 8 条既有警告。工具链间歇出现 R6016 和 rustc 重试提示，核对退出码和测试结果。新增用例覆盖子代理分组、项目更名、取消、指纹不符、缓存损坏、原件消失与 Claude / Gemini 混合来源。
- 未实测真实用户历史、macOS 或 WSL。工作区格式不变，沿用加密的 `history-cache/catalog.bin` 和 `events.bin`，请求缓存新增可选来源字段，旧版忽略它。回退无需迁移，也可退出后移除这两份缓存重建。

# Windows · 2026-12-28 · 状态栏配置环境与方案交互（TEMP）

- fmt、工作区测试（835 通过、22 忽略）通过，Clippy 只有 8 条已有警告。方案命名、删除后名称对齐和旧配置读取由单元测试覆盖。
- 未做实窗检查：下拉框、确认卡片、命名输入与输入法、中英文和明暗主题均未核对。

# Windows · 2026-12-28 · 隐藏未使用的 Antigravity 模型组（TEMP）

- 在仅含本次改动的独立 worktree 中：fmt、工作区测试（834 通过、22 忽略）通过，Clippy 只有 8 条已有警告。
- 本机 agy 1.6.4 真实返回中，未用过的 Claude / GPT 两个窗口剩余比例为 1 且不带重置时间，没有字段能区分没有该额度与从未使用。忽略测试 `live_agy_usage` 改后只剩 Gemini 的 5 小时和每周。
- 未做实窗检查；用过后重新出现只由单元测试覆盖。

# Windows · 2026-12-28 · 会话费用计入子代理（TEMP）

- fmt、工作区测试（833 通过、22 忽略）通过，Clippy 只有 8 条已有警告。覆盖工作流子目录、独立 worktree、分叉重复回复、未写完的行、Codex 多级父链与继承累计值、归属不符。
- 两个真实 Claude 会话（10 个和 7 个子代理）由忽略测试 `live_agent_usage` 统计，各模型四类 Token 与独立脚本逐项一致，首次读取不到 0.2 秒。
- 未做实窗检查，未用真实 Codex 子代理核对总数，未验证 macOS。

# Windows · 2026-12-28 · 套餐额度隐藏规则与悬停卡片（TEMP）

- fmt、工作区测试（831 通过、21 忽略）通过，Clippy 只有 8 条已有警告，均不在本次改动的文件中。
- 实窗：独立 FARDOCK_HOME、替身 CLI，接口返回换成本地文件（临时补丁未提交）。核对 Antigravity、Codex 的进度条与预警色，DeepSeek 余额，点击后卡片保持并显示正在刷新，刷新失败沿用上次结果；无法识别的 API 地址和 Qwen 终端整项不显示；中文暗色、英文亮色。
- 失败提示末尾的「显示上次结果」在截图后补上，未再截图。未用真实账号验证，未验证 macOS。

# Windows · 2026-12-27 · 移除启动记录（TEMP）

- fmt、工作区测试（805 通过、21 忽略）通过，Clippy 只有 7 条已有警告。旧版 v1 配置带启动记录和对应快捷键时可正常读取，由单元测试覆盖。
- 未做实窗检查。保存后的配置与新备份不再含启动记录；旧版程序会拒绝导入新备份（旧版校验要求该字段）。

# Windows · 2026-12-27 · 套餐额度跟随终端与全部供应商（TEMP）

- 后续按要求删除需要另配凭据的来源（火山方舟、ZenMux、智谱团队版）及「额度」备用密钥，只用现有登录和供应商当前启用的密钥查询。下文涉及这三家和备用密钥的内容是删除前的记录。删除后工作区测试 805 通过、21 忽略，Clippy 只有 7 条已有警告；未再次实窗验收。
- 查询参照 cc-switch（MIT，be8dddcd）与 CodexBar（MIT）。地址固定在白名单内，密钥只发往所属服务商，不跟随重定向，不写日志。
- 在仅含本次改动的独立 worktree 中：fmt、工作区测试（806 通过、21 忽略）通过，Clippy 只有 7 条已有警告。覆盖服务商识别、各接口解析、火山签名、备用密钥、WinHTTP 与 curl 请求一致性、旧信息栏配置合并。
- 全量测试多次重复中，`ai_tree_budget_applies_across_branches` 失败过一次，原因未确定，单独 8 次和后续全量均通过，本次未改该模块；测试进程另有两次中途崩溃，一次在注入模块 MozartBreathCore.dll，一次为 ntdll 堆损坏，后者在改动前及其他程序中已有同类记录，根因未确定。额度与网络相关 39 项连续 69 轮无失败。
- 用无效密钥直连：DeepSeek、阶跃星辰、OpenRouter、Novita、MiMo、Ollama Cloud、Command Code、智谱、MiniMax、Kimi、OpenCode Go、硅基流动国内站、火山方舟均返回鉴权失败，说明接口仍在。硅基流动国际站返回 HTTP 410，官方已停用该余额接口。ZenMux、Grok、Gemini 的接口在本机网络不可达。
- 实窗：独立 FARDOCK_HOME、替身 CLI、合成登录，用未提交的临时补丁把接口返回换成本地文件。依次打开 Claude（指向 DeepSeek）、Codex、Kimi、DeepSeek Harness、Qwen，额度随终端切换，Qwen 不显示；核对预警色、悬停提示、点击、中英文、明暗主题，以及旧的三项额度合并为一项。验收后缩短了设置说明，未再次截图。
- 未用真实账号或有效密钥验证任何第三方返回；未验证 macOS、显式代理和 SSH / WSL 终端。

# Windows · 2026-12-27 · Antigravity 额度（TEMP）

- 命令与分组参照 cc-switch（MIT，be8dddcd）。本机 agy 1.6.4 已登录，忽略测试 `live_agy_usage` 实际返回 Gemini 与 Claude / GPT 两组的 5 小时、每周额度；多次查询前后 agy 会话数不变，没有残留 agy 进程。
- 在仅含本次改动的独立 worktree 中：fmt、工作区测试（793 通过、21 忽略）通过；其中 `external_edits_reload_clean_tabs_but_never_replace_newer_input` 曾在并行负载下失败一次，单独 8 次和再次全量均通过，本次未改动该模块，Clippy 只有 7 条已有警告。覆盖分组解析、缺失比例、无计量窗口、版本与网关判断、超时清理进程树、旧信息栏配置迁移。
- 实窗：独立 FARDOCK_HOME、真实 agy。核对中英文、明暗主题、分组悬停提示、点击刷新，以及设置页的位置与说明。
- 未验证：未登录、断网、显式代理、网关账号、低版本 agy 的实际返回，WSL 内的 agy 与 macOS。

# Windows · 2026-12-27 · 终端信息栏套餐额度（TEMP）

- 参照 cc-switch（MIT，be8dddcd）的额度查询，接口地址固定在白名单内，令牌只发往对应官方接口，不跟随重定向，不写日志。
- 在仅含本次改动的独立 worktree 中：fmt、工作区测试（784 通过、20 忽略）通过，Clippy 只有 7 条已有警告。
- 实窗：独立 FARDOCK_HOME、合成登录文件，用临时补丁把接口返回换成本地文件，未联网。核对中英文、明暗主题、预警色、悬停提示、点击刷新、未登录和令牌过期提示、设置页 18 项的计数与顺序。临时补丁未提交。
- 未用真实账号在线查询：本机没有 Claude / Codex 官方登录文件，也没有可识别的编程套餐供应商。未验证 macOS、显式代理和实际接口返回。

# Windows · 2026-12-27 · Antigravity CLI 图片粘贴（TEMP）

- 原因：图片目标格式把 Agy 固定列为不支持，未发送任何内容。agy 1.4.9 更新日志已加入图片路径转附件。
- 在 winpty 伪终端中用 agy 1.6.4 只粘贴、不提交：双引号路径的单图、双图（含中文、空格、单引号）均显示 media attached；`@` 前缀和 PowerShell 的两个单引号转义只留下文字。Windows 改用双引号，WSL 与 macOS 用 POSIX 单引号。
- 未做 FarDock 实窗按键、WSL 内 agy 和 macOS 验收。

# Windows · 2026-12-27 · 独立插件市场上线

- 独立仓库初始化提交 `d13ffd2`。从公开 Release 重新下载原签名目录与 Tap Code 0.10.0 Windows x64，验证序号 10001、撤销记录 0、包长 1,795,549 字节和签名。先发布插件快照并匿名回读，最后发布固定 v2 目录。新旧索引、包 SHA-256 分别一致；未动旧仓库或签名密钥。
- 在隔离桌面用上次的 TEMP 包选择自定义市场和官方签名，测试连接显示 1 个可用条目，保存、安装预览、确认安装及检查全部更新成功，来源为新仓库且签名有效。未启动插件、未触碰使用中的工作区。此时没有更高版本可测升级。

# Windows · 2026-12-27 · TEMP 插件市场来源

- 本机工具链 Rust 1.100.1。格式、工作区检查通过，Clippy 完成，现存 7 条警告位于编辑器、历史和侧栏。首次全测与 release 编译并行，ConPTY burst 测试到达时限；不改测试，工作区以 2 线程复测 768 通过、19 忽略、0 失败。另跑桌面网络与本地发布产物两项忽略用例，均通过，真实下载并验证 Tap Code 0.10.0。
- 隔离桌面和临时数据目录实测两个插件页签的齿轮入口、错误地址、Esc/遮罩、HTTPS .git 地址、在线测试、保存、目录回显、恢复默认；合成测试验证重开、取消、同名不同签名、不允许缓存冒充联网、撤销与跨镜像防降级。
- 发布工具 13 项离线用例通过。NSIS 隔离安装/升级/卸载保留数据和同名文件保护通过，release 安装包 CRC 与便携包三项载荷比对通过。未执行 macOS、跨仓库实际发布或默认源迁移。

# Windows · 2026-12-27 · 空工作区旧版数据导入提示

- 恢复并合并到最新 `origin/clim-gpui` 后，Windows x64 `cargo check --workspace`、格式检查通过；旧版安装检测测试 3 项、导入相关测试 15 项通过。
- 全工作区 Windows 测试为 772 通过、20 忽略、4 失败；失败均为 `src/wsl/tests.rs:124` 的 WSL 测试超时，本机未能完成 WSL 实测。Clippy 初次检查发现新检测代码两项范围/整除风格警告，已修正并复跑通过；最终保留 7 条与本次改动无关的既有警告。
- 未打包或实窗测试。数据目录检测只读；提示仅在工作区空时触发；真实导入仍经现有目录选择或预览确认。

# Windows · 2026-12-27 · 面板信息行和 Tap Code 布局（本地开发）

- 宿主插件/市场 67 通过、7 忽略；SDK 12 通过；插件 39 通过、7 忽略。覆盖同区动作校验、菜单切换与取消、保留确认、旧宿主回退、版本摘要和同名设备。改动 Rust 文件格式及 Git 差异检查通过。
- 独立运行 examples/plugins/tap-code/smoke.py，使用本地调试构建、临时目录、随机回环端口与模拟手机，验证四区、项目绑定和选择登记、目录预览、选源、扫码配对流程、撤权、重启风险及插件离线后手机续聊。早先与编译并行时，分别在确认绑定和再次配对出现过一次失败，单独复测通过，原因未确定。
- 当前仅主屏，未做 GPUI 实窗视觉与真机网络验收；未部署、发布或切换实际内核。旧宿主不发送扩展字段，旧插件仍按原布局显示。

# Windows · 2026-12-27 · 1.5.9 插件市场更新修复

- 1.5.8 首发包请求 v2 索引，但下载前的地址校验只接受 v1，导致「检查更新」误报无法联网并回退缓存。现由目录同步和地址校验共用索引路径，保留对额外参数、未知目录、越界下载和异常跳转的拒绝。
- 格式、编译检查及 8 项网络和市场回归通过。使用正式市场公钥运行 `cargo test --workspace --locked live_market_download_through_desktop_transport -- --ignored --nocapture`，在空临时目录经桌面网络栈同步线上目录，下载并验签 Tap Code 0.9.0。未使用已有缓存，未安装插件或操作用户工作区。未验证实窗、显式代理和 macOS。
- Windows x64 release：安装器版本和 CRC、便携包内容、正式市场公钥及 v2 索引路径检查通过。安装包 SHA-256 892f2877e365dffa6be46557daea6ab3878db9ff5ff57294bd291d53e999992d，便携包 SHA-256 efdad2d9459b46f3a42e792040aec5216eb45396975693ac12f51885411ec94a。保留 1.5.8 回退包（该版无法在线刷新 v2 目录），未覆盖现有安装。

# Windows · 2026-12-27 · 1.5.8 与 Tap Code 0.9.0 市场发布

- [审核源码 0885a7a](https://github.com/GAMPA228/FarDock/commit/0885a7a) 仅含市场、SDK、插件及工作流说明；主程序在本地发行。前期一次工作流换行错误已恢复；误触发的云端发布在 pending 阶段取消，执行任务数为 0。[最终个人仓库审核](https://github.com/GAMPA228/FarDock/actions/runs/52000618763) 四平台构建和 review 成功，云端签名和发布均跳过。仅有 Windows x64 插件上架。
- 本机核对源码、包内程序与发行程序摘要、公钥后签署 [9001 快照](https://github.com/GAMPA228/FarDock/releases/tag/plugins-52000618763-1)。独立 [plugin-store-v2](https://github.com/GAMPA228/FarDock/releases/tag/plugin-store-v2) 索引及 0.9.0 签名包逐字节回读一致，包 SHA-256 b49fb460db7290493fef969692ae62acfdf1656fcc608358be780a2117cf5bd2。旧目录 4001 未变。缓存首次沿用旧序号及撤销记录，写入独立文件。新目录问题须发布更高序号的修复，不覆盖旧目录。
- fmt、check、工作区测试 762 通过、18 忽略，Clippy 7 条已有警告，SDK Python 11、市场离线 11、Tap Code 36 通过。首次模拟发布未提供旧索引，已补签名旧目录夹具；原面板测试未配置公钥，改为使用构建时公钥。另测签名包冷启动、真实签名 0.8.0 → 0.9.0 保留数据升级和线上回读包加载、安装、启用、卸载通过。
- Windows 安装与便携包通过打包器校验，SHA-256 分别为 37cc150ab975fade7567e17b56a4e893ba7a9e7eda32e4cf43f4bffc46638c3c、b697b9ad5c598e95ec7451e5ccac938d5928e18bd1dba3ea2fd3e0f130202c4d。未修改用户安装、内核或配对，未做实窗和手机验收。回退主程序前先在新版中回退插件或恢复旧插件目录备份。

# Windows · 2026-12-27 · 声明式命令与插件入口（TEMP）

- 工作区 fmt、check、全量测试（762 通过、18 忽略）、全目标 Clippy（原有 7 条警告）完成。有一轮并发运行时 4 个终端用例未及时取得预期输出，全量复测及终端单线程复测（15 项）通过。未修改终端代码。
- SDK Python 11 项、Rust 12 项、市场离线脚本 11 项通过。面板模板生成、清单检查、编译、smoke 与打包通过。Tap Code 0.9.0-dev.1 本地开发包检查、构建及 Rust 测试（36 通过、7 忽略）通过。
- 另在临时宿主运行七组真实进程夹具：SDK 无状态栏面板、要求确认的面板、仅改入口清单且移除状态栏的 Tap Code 测试副本、0.8.0 冷启动、0.7.0 → 0.8.0、开发版冷启动、0.8.0 → 开发版。验证同进程复用、升级保留数据、未确认/只读/错误入口拒绝、停止和禁用。使用本地未签名测试包，不替换正式安装。
- 未做可见 GPUI 窗口鼠标、手机、Mac 或正式发布验收。旧在线目录不支持直接加入扩展清单，发布前已加保护。宿主回退前先移除新格式包（保留数据）或恢复对应插件目录备份。代码图谱不可用或过期，按源码、差异与真实进程复核。

# Windows · 2026-12-27 · 插件控制面板按需打开

- 主程序 1.5.7，Windows x64。fmt、check、全工作区测试（759 通过、17 忽略）、全目标 Clippy（原有 7 条警告）通过。临时宿主分别用 Tap Code 0.8.0 冷启动和 0.7.0 → 0.8.0 运行中升级包实测：首次点击打开、再次打开复用 PID、停止后重新打开、已禁用拒绝；普通命令、只读、版本过期、错误入口和旧面板事件不能拉起插件。
- Windows 安装包与便携包按 release 脚本隔离输出并通过包校验。SHA-256：安装包 `CE58523DBB66A40FB5B20004519CD4F09DB5869E6B54610522EBD06E45962F15`，便携包 `59138A0B063C9A0019CBCF1C1ECE528944FF753411A7F9C7D2B2994119DF4918`。未替换用户程序或服务。仅检测到主屏，未做 GPUI 实窗或手机真机验收。插件协议未改，已有 0.8.0 无需重装；回退主程序前备份工作区。

# Windows · 2026-12-27 · 本地合并上游 8c05431

- 主程序保留 1.5.7。首次测试编译发现两处本地接续用例缺少 WSL 位置参数，改为显式本机环境后，工作区 fmt、锁定依赖的 check 和测试通过（758 通过、17 忽略）；全目标 Clippy 完成，7 条警告位于上游分组、用量报表和实时统计代码。
- 覆盖旧工作区忽略已移除的扩展字段、WSL 路径、长日志接续、终端与 Hook、插件信任和更新检查。主程序检查使用模拟 GitHub 响应验证正式版、预发布与插件标签隔离；未发布或联网升级。另在临时宿主单独运行 Tap Code 0.7.0 → 0.8.0 真实包升级，数据保留和面板检查通过。
- NSIS 隔离脚本以替身程序验证安装、右键、快捷方式、升级、卸载与数据保留；未生成正式发行包，未操作用户安装或服务。未实测 macOS、真实 WSL 发行版、手机和完整 GPUI 窗口。旧版本可能不识别新版侧栏与 PATH 配置，试用前备份数据，回退时使用合并前程序与配套备份。

# Windows · 2026-12-26 · 已安装插件检查更新

- 1.5.7，fmt、workspace check、Clippy all-targets 通过。插件和市场定向测试 62 通过、5 项专用夹具跳过。签名目录离线回退、来源、版本优先级、取消与检查范围均有覆盖。代码索引连接关闭，以源码、差异和实测复核。
- 仅检测到主屏，使用隐藏 GPUI 测试窗口与隔离数据，调用中英文设置页对应动作，验证示例插件单卡、全部检查、本地目录暂时不可用后原目录重试、确认升级 1.0.0 → 1.1.0。未做可见窗口鼠标和像素验收，未在正式线上发布新版本测试。
- target/dist 的 Windows x64 安装器、便携包通过校验，便携程序与 release 一致，包含正式市场公钥和卡片入口。隔离 NSIS 脚本安装、升级、快捷方式、卸载保留数据测试通过。未操作实际安装。

# Windows · 2026-12-26 · Tap Code 0.8.0 首发

- 修复原生 SDK 脚手架漏复制 component.rs，SDK 测试 10 项、Windows 生成工程打包与启动通过。个人仓库发布源码 b3c45f9，[构建与审核](https://github.com/GAMPA228/FarDock/actions/runs/51950643819)通过；签名和发布由本机完成。仅发布 Windows x64。签名索引序号 4001，专用预发布 `plugins-51950643819-1` 和 `plugin-store-v1` 的上传回读一致。桌面加载器在隔离目录通过签名验证、安装、启用、卸载。包 SHA-256 `cb84015c0d8bcd14de0526d2d01e0e40e089a14e929716a43ceb3dd5cd9541bb`。
- 本机 1.5.7 市场公钥版输出至 `target/tap-market-080`，安装器和便携包通过打包脚本校验，确认 EXE 内含正确公钥。未替用户安装，未在真实工作区试切换签名来源。升级与数据保留见[说明](docs/本地插件.md)。

# Windows · Tap Code 市场首发准备

- 仅登记 `fardock.tap-code` 0.8.0 / windows-x64；使用 [发布清单](plugin-store/catalog.json) 复用同一份插件源码。Windows 本地 Python 的 cryptography 在用户包目录，隔离模式 `-I` 不可见，按本地说明用 `-P -B` 执行 10 项发布脚本测试通过。重新构建、一次性密钥签名、桌面加载签名索引并隔离安装、启用和卸载通过。演练不代表已正式签名或发布。

# Windows · 2026-12-26 · Tap Code 管理与手机接入（TEMP）

- 本地升级测试使用 0.8.0 候选包（`target/tap-panel-080/fardock.tap-code-0.8.0-windows-x64.fdplug`，1,788,282 字节，SHA-256 `55a7dc8ada1fc89fe52fd1225d541d7b824fa2f08720a82570d4c8788d936b22`）。清单、CRC、包内程序与 release 一致性及临时宿主 0.7.0 → 0.8.0 运行中升级、数据保留、打开面板通过。可停止插件回退到 0.7.0，不迁移数据。未发布、安装到用户目录或改动实际内核。
- 插件 fmt、离线 check、严格 Clippy 和 36 项测试通过，7 项忽略。首次合并重启风险判断时误要求显式 `restartEnds=false` 也必须有 ID，原兼容用例失败；已恢复原规则，仅省略标记时要求有效 ID，保留未知状态拦截。额外启用 `CLI_MANAGER_TAP_CHECK_ENTRY` 时宿主先受 Windows Job 限制，未到非法票据检查，需在支持独立启动的环境另测；普通升级用例不含该附加项。
- [隔离回环联调](examples/plugins/tap-code/smoke.py)通过：真实 Core 与开发版插件进程、中英文面板、目录选择与多选登记、解绑不撤权、二维码模拟配对与撤权、运行摘要和旧操作拒绝。插件退出后，模拟手机按项目读取两份合成 Codex 日志，续聊登记项目的原始 ID，CLI 替身追加回复，桌面历史读取器找回同一 ID 和新回复。未测 GPUI 实窗、手机真机、真实账号或 Claude 端到端，未切换真实网卡或重启用户服务。

# Windows · 2026-12-26 · 通用插件更新与手机接续

- TEMP 插件响应和更新入口：Rust 1.100.1 的 fmt、check、全工作区测试（683 通过、14 忽略）及 Clippy 通过。真实子进程覆盖初次响应错误、启动后超时、重新启动、升级回退；目录测试覆盖签名来源不同不推荐更新。另单独执行 Tap Code 0.6.0 → 0.7.0 隔离升级及面板测试通过。未验 GPUI 实窗、macOS 和正式市场，未改用户安装、内核或线上配置。

- 本地 `target/tap-panel-070`：宿主 1.5.7 新构建便携预览（非旧同号安装版）和 Tap Code 0.7.0。Release 编译与许可收集通过，便携包只含与编译结果一致的 EXE、许可证；插件包内程序一致，SHA-256 `1eb65e85ed9ba0dfc0825168b9c603ea3bf1873cdb50bd944b95ad4656929854`。未安装、推送或发布。先升级宿主再更新插件；回退宿主前先停止并回退插件至 0.6.0。自动恢复仅限本次激活过程，不回滚插件自行写入的私有数据。
- 宿主插件测试 56 通过 / 5 忽略。临时目录中真实签名子进程验证：篡改不打断原 PID；更新后保留设置；新包无法应答上下文时回退、重新启动、ping 通过并保持原上个版本；已停用或停止的不会被拉起。初次坏包样本被预检提前拒绝，改用有效签名但不支持声明能力的程序覆盖启动失败。另显式执行本地真实包 0.6.0 运行中更新至 0.7.0、保留数据文件、打开面板、ZIP 选择及真实 GitHub 检查通过。
- 插件 41 通过 / 7 忽略；Python SDK 10 通过。宿主与插件 fmt、定向 Clippy、清单检查通过。回环隔离冒烟覆盖无终端菜单、绑定收起/展开、目录选择与取消、批量同步、原生历史接续、旧会话复用、模拟手机配对撤权、更新频道。未做 GPUI 实窗、手机真机、macOS 或真实市场发布验证。没有操作用户的内核及安装数据。

# Tap Code 插件 0.6.0 · 2026-12-26 · 内核更新

- 只更新 Windows x64 插件，沿用有路径选择器的 1.5.7；`target/tap-update-060/fardock.tap-code-0.6.0-windows-x64.fdplug` SHA-256 `1bf5e9974ca75131ed9595bf988dd7327bc1bb9fbe0bdf0e611cc5d36456f62b`。包内程序与 release 产物一致。保留插件数据即可换回 0.5.1；旧插件不读取新频道、暂存和回退记录。插件降级不会自动切回旧内核。
- 插件 fmt、Clippy（所有目标，警告视作错误）、清单检查通过；45 通过、7 忽略。另显式执行宿主临时装包、打开面板、ZIP 预览和取消 1 通过。隔离回环冒烟覆盖合成索引、模拟网络失败、来源切换与取消、历史接续、配对模拟。测试初次把「重新选用」误判为仍有安装目标，已细化到检查实际安装与取消入口后重跑通过。
- 用公开 GitHub 实际索引回放到包内插件的 releaseFile：官方 pre-0.0.4 摘要匹配，GAMPA228/tapcode 暂无公开发布，不自动换源。未通过用户的真实代理下载或发布新版。只读本机同频道更新提示，GitHub 查询和下载须用户确认。
- 显式隔离服务测试通过：以已核验 82a5e71 程序构造不同版本元数据，验证暂存不中断、错误摘要拒绝、模拟启动失败恢复原服务、切换、回退、空闲重启和监听失败恢复。环境报告 restartEnds=true，验证阻止中断风险会话，不代表新旧不同内核或跨版会话保活通过。未修改用户服务、配置或安装，未做手机真机和 GPUI 实窗验收。

# 1.5.7 · 2026-12-26 · 插件面板和路径选择

- Windows x64 新构建与 Tap Code 0.5.1 配套使用，隔离交付目录 `target/tap-panel-051`，未覆盖 dist。按仓库脚本仅重定向输出路径，安装包与便携包校验通过，另复核 .fdplug 内的 EXE 和实际构建产物一致。复用已核对的 Core 82a5e71 ZIP 和同名摘要，四份文件散列见同目录 SHA256SUMS.txt。
- 宿主插件测试 56 通过、5 忽略，另显式执行真实 .fdplug 临时 Host 加载、真实 ZIP 预览与取消 1 通过。插件 44 通过、7 忽略；SDK Rust 12、Python 9 通过。主程序与插件 fmt、定向 Clippy（-D warnings）、插件清单检查通过。
- 临时数据与回环 Core 冒烟覆盖预览、取消、摘要变化拒绝保存、来源重置、选择目录后不写入、取消及确认添加、选择性同步、续聊与模拟手机。只验证了失焦状态逻辑和实际 RPC，不等于人工操作系统对话框；本机仅检测到主屏，未抢焦点做实窗 Alt+Tab 测试，未安装、未切换真实服务。回退时先恢复配套旧插件和宿主；设置文件格式不变。

# 1.5.7 · 2026-12-25 · GPUI 开发版

## Tap Code 独立插件

**跨端接续第 5 轮 · Windows x64 本地候选包 · 2026-12-25**

- 未另定版号，隔离目录 `target/tap-qa-82a5e71`：使用现有版本 1.5.7 / 0.5.0，未覆盖发行目录。独立 fork 提交 `82a5e71` release 的服务端和 Git helper、管理/卸载脚本、版本信息、许可与第三方声明生成内核 ZIP，未包含 Web 前端。对应版本 `pre-0.0.4-fardock.82a5e71`，ZIP SHA-256：`2fda50d307e358909af07d221bf5164d59da83058383ff45e9aaba6cf847c3a5`。各包校验见本机 SHA256SUMS.txt。
- 工作区 680 通过、14 忽略；插件 43 通过、7 忽略；SDK Rust 12、Python 9；内核 history 专项 13 项通过，非全库。格式和插件 Clippy、清单、包内文件及 CRC 校验通过。原生宿主测试加载实际 fdplug，从临时库安装、授权、启动、打开面板并拒绝无效服务票据。NSIS 使用隔离注册表、快捷方式与目标目录，替身及正式二进制均通过安装、更新、卸载与数据保留，不是对用户安装目录执行。
- Release 内核和插件回环联调通过：离线 ZIP 路径提交、仓库设置、断线续接、输入权、配对与撤权、同步、模拟手机续聊、桌面读取同一线程的新增回复。单独对成品 ZIP 执行本机路径安装和隔离服务测试：首次严格保活用例失败，日志确认 Windows Job 禁止子进程脱离、测试 Shell 报 restartEnds=true。保留原严格检查，显式选择风险保护用例后验证拒绝中断测试会话、仅结束该隔离 Shell 后重启换 PID、端口占用恢复原监听及服务、最后停服。未证明此环境下带活跃会话无损重启。
- 仅检测到主屏，未开启 GPUI 窗口。无手机真机或真实供应商参与。升级前备份，主程序与插件成对替换，卸载旧插件不要勾清除数据。先在插件填版本、ZIP 绝对路径和摘要，保存后停服切换，不必卸载旧内核。回退使用原受管版本及配套主程序和插件，保留配置和历史。

**跨端接续第 3–4 轮 · 2026-12-25 · Windows x64 开发源码**

- 主程序工作区 check、测试（680 通过，14 忽略），插件测试（42 通过，7 忽略），两边的格式检查、全目标 Clippy（拒绝警告）及插件清单检查通过。另单独运行 `isolated_custom_release` 通过。
- 第三轮：按[插件文档](examples/plugins/tap-code/README.md#本地构建和隔离检查)使用 fork `82a5e71` 的 Windows debug EXE、管理及卸载脚本合成 ZIP，隔离安装、摘要不符保留原指针、升级、切回保留的旧版本、数据保留及 EXE 篡改拒绝通过。两个测试版本号使用同一份测试二进制，未在真实服务上切换，也未从新安装目录启动或卸载服务。自定义源保存、无摘要拒绝、重开读取、恢复默认和模拟 GitHub 回调通过。未联网下载实际自定义 ZIP，非 GitHub 直链不使用宿主代理。
- 第四轮：真实隔离 Core、插件 RPC、CLI 替身与桌面历史测试程序运行 `smoke.py --desktop-test`。验证项目与历史优先、选择同步与重复登记、配对时不切换目标、模拟手机扫码协议与授权撤销、断线恢复、复用运行中会话及插件退出后手机到桌面的历史回程。目录冲突、搜索、网卡排序、设备活动等另有单元测试。未操作真实用户数据、网卡、手机或 GPUI 实窗，未打包、安装到用户目录或发布。第 5 轮仍需成套验收。
- 回退：编辑来源可取消，恢复官方默认后保存不会自动切换内核。切换前备份配置和数据，按原包与原摘要停服确认回切；旧插件无法管理新的自定义版本，回退宿主及插件前先处理内核。

**跨端接续第 1–2 轮 · 2026-12-25 · Windows x64 开发源码，未打包、未安装**

- 撤下宿主、SDK 和插件的供应商交付、映射与跟随。新建使用 Core 默认，带原关联的历史由 Core 续用原配置；不会随着桌面供应商变更而改写。保留旧数据和已创建的 Profile。原插件必需的协议已撤下，升级与回退都用配套的宿主和插件；保留原有安装包和 Core 数据，回退后核对旧映射。桌面历史索引 v2 首次重建，不修改原始日志。
- 主程序工作区检查、测试（680 通过，14 忽略），插件（35 通过，6 忽略），SDK（Rust 12、Python 9 通过），主程序与插件格式检查、全目标 Clippy 拒绝警告、插件清单检查通过。独立 Core `82a5e71` 构建及 `--test all history::` 13 项通过，未跑整个 Core 测试集。并行复测时曾遇到桌面 PTY 退出断言失败、插件面板 RPC 超时；未放宽断言或超时，单独复测 PTY、工作区 4 线程及完整联调均通过，未确定并发失败原因。
- 按[插件说明](examples/plugins/tap-code/README.md#本地构建和隔离检查)用真实 Core、插件和 `--desktop-test` 隔离运行。验证了配对和撤权、项目选择同步、工具筛选、按 ID 搜索、刷新、旧关联续聊、复用已运行会话与新建默认配置。退出插件后，用模拟手机令牌读取指定项目中带 320 KB 指令的合成 Codex 日志，验证 CLI 替身收到 `resume <原生 ID>` 并写回回复；结束该进程后，桌面读取器按同一项目读到两条消息，可搜到新增回复并生成同一 ID 的续聊参数。Claude 覆盖独立日志解析、刷新和续聊参数测试，未做手机链路联调。
- 两端需访问同一日志根，不扫描未授权的额外 Home；日志头探测上限 8 MiB。Core 先按时间排序并按工具和原生 ID 去重，再按每工具项目 200 / 全局 300 截断。插件搜已返回摘要；桌面历史保留不同日志文件以免归档或删除错对象。未验收真机、真实模型、GPUI 实窗、macOS 或双端同时操作。新 Core 二进制不在现有插件的服务管理校验范围，需手动连接；未替换运行中的服务。

**解耦第 3–5 轮 · 2026-12-25 · Windows x64，1.5.7 / 0.5.0 本地同版重打**

- 主程序工作区检查、测试（686 通过，14 忽略）、插件（39 通过，6 忽略）、Rust SDK（12 通过）、Python SDK（9 通过）；宿主、插件和 Rust SDK 的 fmt、全目标 Clippy（拒绝警告）通过。以下专项独立执行，不代表所有忽略项均已覆盖。
- 真实官方 656、隔离安装目录和合成凭据：Codex / Claude 配置写入及错误版本、额外字段、后端不符、重复写入拒绝通过。独立入口工作进程退出后服务仍存活，重启保留原 Shell 会话，端口占用恢复原配置和服务，最后停服。自编译构建没有扩大自动导入或设备签发权限。
- 发行目录 fdplug 通过宿主包回归和隔离 Core 冒烟：断线续接、丢回执不重复执行、控制权转移、模拟手机配对及撤权、同目录不同项目、双供应商新建与原生历史续聊、缺少关联时拒绝、运行中复用。新终端先收到控制权再启动 CLI，早期冒烟立即终止偶发超时；改为等 CLI 替身实际输出对应配置标记后再终止，复测通过。
- NSIS 和 ZIP 内容校验、隔离安装、升级、快捷方式、目录右键、卸载保留数据通过。未操作真实服务、账号或网卡，未实测手机及整套 GPUI 点击流程。手机直接向 Core 重启不经过项目跟随。使用[同版替换步骤](examples/plugins/tap-code/README.md#使用)，回退前先改回固定配置或 Core 默认，备份数据，宿主与插件成对回退并复核映射。
- SHA-256：
  - `CLI-Manager_1.5.7_x64-setup.exe`：`41898487D0BDCA73A543C2EF52D572E95853F1F47E5D368E0D55E1C2E6294DCB`
  - `CLI-Manager-V1.5.7-Windows-x64-portable.zip`：`0B95BCB6F8F327D52A0679073F2E6554CAD8629B8C8D1C1594AFABE502215F82`
  - `fardock.tap-code-0.5.0-windows-x64.fdplug`：`2725B5E1285FE29C43D43B4DB4DBB8C0C8F0F705B91069EE982534EDEC947344`

**解耦第 2 轮 · 2026-12-25 · Windows x64，开发源码，未发布**

- 启停、重启、监听切换与失败回退迁至插件。宿主仅在 v2 明确确认后重新核验同一包，运行固定独立入口；停止不使用独立进程。其他面板和终端的 Job 回收规则不变。旧宿主与旧插件须成对回退，未迁移用户数据。
- 方案取舍：授权测试的随机无触发器计划任务能独立启动，但官方 656 日志报告 Job 禁止 Holder，Shell 标记 restartEnds=true；确认被拦截、结束测试会话后空闲重启通过。此方案未保留，验收后专项任务、测试进程和实例目录均为 0。当前宿主遇到不允许独立启动的 Job 会在停服前报错。
- 隔离测试 isolated_service_cycle：指定 TAP_QA_ARCHIVE 为已核验官方 Windows ZIP。直接 cargo test 启动时，Cargo 所在 Job 拒绝独立进程（OS 5）；改为 cargo test --no-run 编译后在允许独立启动的 Windows 环境单独运行测试 EXE（isolated_service_cycle --ignored --test-threads=1）。临时目录、随机回环端口、测试设备：工作进程退出后服务存活；过时进程时间戳被拒绝；真实重启更换 PID、原运行中 Shell ID 及保活状态不变；注入已占用回环端口，核对原配置逐字恢复、再次启动及会话续接，最后终止测试会话、停服。未改真实服务、账号、网卡或登录任务。
- 宿主工作区 684 通过、14 忽略，插件 38 通过、6 忽略，SDK Rust 11、Python 9 通过。工作区 check、三套 fmt 与 Clippy 全目标拒绝警告、插件清单通过。临时插件包 tap_dashboard_package_roundtrip 启用 CLI_MANAGER_TAP_CHECK_RELEASE 和 CLI_MANAGER_TAP_CHECK_ENTRY：真实 GitHub 版本查询、已核验包的独立入口拒绝非法请求（未访问真实安装目录）。另用隔离 smoke.py 复测重连、控制权、模拟手机配对、项目选择和历史续聊。清理测试包、官方 ZIP 和测试日志。
- 未手点 GPUI 完整退出流程、未接手机真机、未切换实际网卡、未更换或启停用户自编译服务。设备授权和供应商导入保持原信任范围。后续按[解耦计划](docs/Tap-Code跨端终端计划.md)继续。

**解耦第 1 轮 · 2026-12-25 · Windows x64，开发源码，未发布**

- 入口：插件控制面板 → 宿主确认 → 插件指定 GitHub 仓库和资源 → 宿主受限传输 → 插件读取临时文件、校验、部署。卸载在插件本地完成，无下载。旧插件不可回退到宿主安装，新插件要求 `component.package.v1`。服务启停、供应商交付仍是旧信任边界。
- 宿主工作区 684 通过、15 忽略；插件 37 通过、4 忽略；SDK Rust 11、Python 9 通过。三个 Rust 工程 fmt、Clippy（所有目标，警告视为错误）及插件清单检查通过。首次把工作区测试的 TEMP 指入 Git 仓库导致路径隔离相关 8 项失败，改回系统临时目录两次全绿；SDK 新增测试最初重复声明模板自带能力，修正样例后通过。
- 另跑插件两个忽略测试：真实官方 Windows ZIP 在临时目录安装、停止状态从 pre-0.0.3 升至 pre-0.0.4、卸载保留配置和数据，未启动受测内核。锁住版本指针模拟发布失败回退、包散列不符、目录变化、运行标记拒绝也已覆盖。
- 临时插件包通过 `tap_dashboard_package_roundtrip`（设 `CLI_MANAGER_TAP_CHECK_RELEASE=1` 走真实 GitHub 版本查询）。独立 smoke.py 以隔离服务验证合成发布列表、过期回执、失败原地反馈、重连、模拟配对及历史续聊。未用实际用户目录安装或升级，未验证真机、新内核发布渠道或供应商继承。测试包及下载的 ZIP 已清理。

**自有 Core 兼容验证 · 2026-12-25 · Windows x64（未部署）**

- [Core 仓库](docs/Tap-Code跨端终端计划.md#当前结论) 基于官方 656（`core-pre-0.0.4` / `85b9c6c`），本地 `fardock/history-compat` 的 `308cf6c` 只改历史读取与测试。Codex 首句可能在 256 KiB 后，按完整行读到首句或隐藏线程即停，上限 8 MiB；Claude 与尾部范围不变。
- 新回归在修复前项目匹配 0/2；修复后改动文件 rustfmt、锁定依赖离线构建及 `--test all history::` 9 项通过。用同一批 28 条合成 rollout 测移动端所用的 `/history?agent=codex` 和带 `projectId` 的查询：官方 6/14，兼容版 14/14，两种查询均排除 14 条子代理或环境记录。
- 隔离 Core 与 0.5.0 插件：临时将 smoke.py 续聊样例替换为首句前超过 1 MiB 的新版记录，历史选择、测试 CLI 重复续聊、模拟扫码和重连通过。未用真机、真实账号或原始会话做续聊；宿主和插件的受管安装及身份校验仍指向官方版。

**0.5.0 / 宿主 1.5.7 · 2026-12-25 · Windows x64**

- 主程序 fmt、check、严格 Clippy 通过；工作区 687 通过、16 忽略。插件 32 通过、2 忽略；SDK Rust 10、Python 8 项通过；两者格式和严格 Clippy 通过。
- 项目测试覆盖按关键词勾选、反选、清空、无效路径、只交付已选子集、快照校验以及 60 KiB 上限。供应商测试覆盖不同于默认的选择、逐项授权和撤回、授权后密钥变更、同名与容量限制、部分失败中止；插件测试覆盖旧映射、独立选择和导入结果核实。
- 临时 GPUI 验收入口（已移除）在扩展屏用 38 个合成项目和 9 个合成供应商打开两个选择弹窗，检查布局、输入、禁用和取消回到仪表盘。未逐项用鼠标提交，不在用户环境同步或导入。未在真机检查手机、账号和网卡切换。
- 使用临时 Core 656 副本单独执行 isolated_core_login（无当前项目导入，检查连接文件未变）、official_core_accepts_isolated_profiles（合成密钥）。release 插件 smoke.py 覆盖部分项目同步、独立 Core 选择、模拟扫码、会话重连和续聊。另以实际插件包跑 tap_dashboard_package_roundtrip 通过；不是用真实账号完整走查。
- 插件清单与二进制、安装器版本与 CRC、便携包及 release 主程序比对通过；隔离安装脚本使用替代载荷验证安装、升级、卸载和保留数据。先升级主程序后更新插件；需回退时先回退插件再使用 1.5.6，核对项目配置。已创建的 Core 配置不会自动撤销。

**0.4.1 / 宿主 1.5.6 · 2026-12-25 · Windows x64**

- 宿主、插件、SDK 格式及严格 Clippy 通过，工作区 check 通过。工作区 681 通过、16 忽略（移除磁盘统计及对应测试）；插件 29 通过、2 忽略；SDK Rust 10、Python 8 通过。另单独执行 isolated_core_login、tap_dashboard_package_roundtrip 均通过，后者使用实际 0.4.1 发行包在临时宿主中安装、启用、启动、检查手动连接仍返回仪表盘，未授权真实账户。
- release 插件与隔离 Core 656 重跑 smoke.py：原地项目选择、映射、历史切换、重启影响、一次授权登记与重复同步、跳过无效目录、保活及断线去重、只读接管、退出、模拟扫码授权与撤销、测试 CLI 续聊通过。各面板响应检查布局和动作全集，忙时轮询、项目快照变更、过期选择另有测试。
- 扩展屏隔离 GPUI 实窗检查单列、双列和原地确认布局（测试数据与模拟确认，默认取消）。未在真实工作区逐项点击，不代表真机扫码、实际网卡切换、真实账号或内核升级与卸载通过。
- Windows x64 release 安装器版本与 NSIS CRC、便携包与 release 可执行文件逐字节比对、插件清单与入口比对通过。隔离安装脚本以替代载荷验证安装、快捷方式、升级、卸载、保留数据，不替用户安装正式包。先更新宿主再更新插件；需回退时先在插件管理中回退插件，再使用 1.5.5。

**0.4.0 / 宿主 1.5.5 · 2026-12-25 · Windows x64**

- 主程序格式、check、严格 Clippy 通过，工作区 682 通过、16 忽略；SDK Rust 10、Python 8 项通过。插件 25 通过、2 忽略，另测 `isolated_core_login` 通过，严格 Clippy、清单校验通过。独立执行下列需本地组件的测试，不叠加计数。
- 实际发行目录中的 .fdplug 由临时 Host 经开发模式检查、安装、启用及启动；控制面板双区、跨项目失效及手动连接入口通过，未创建连接记录。隔离扩展屏 GPUI 使用来自隔离 Core 的面板响应（替换二维码与过期时间），检查宽窗双列、窄窗单列、滚动；未逐项点击全部命令。临时验收入口已移除。已验证非法布局、重复或隐藏按钮与未授权的保留命令被拒绝。
- `component::deployment` 包含联网下载已核验 Core pre-0.0.4 到随机测试实例、安装后不自动启动、用官方脚本卸载后保留 server.env 与数据。模拟目录验证升级发布、锁阻断与回退，未执行真实旧版本升级。另在独立 AppData 与随机端口用官方程序副本验证启停、重启更替 PID、原有会话和 Shell 变量保留。
- `plugins::profile_import` 使用官方 Core 656 副本与合成配置，新建 Codex、Claude Profile，核对同名不覆盖、错误后端、非 Core 监听与无明文回显。未操作真实账号或服务。插件 smoke 通过断网丢 ACK、接管、状态保持、退出码、模拟手机扫码认领与撤销、项目同步、供应商下拉、原生历史与重复续聊（临时 CLI 替身）。未验证手机真机、实际网卡切换、真实 CLI 计费请求及完整界面点击导入。
- release 编译 67.84 秒、打包 21.23 秒；安装器版本、NSIS CRC、便携 ZIP 和插件包完整性、二进制一致性通过。隔离 NSIS 替代载荷通过安装、升级、右键、快捷方式、卸载保留数据；没有运行用户安装目录中的程序或正式安装器。升级与回退见[插件说明](examples/plugins/tap-code/README.md)。

**0.3.0 · 2026-12-25 · Windows x64，隔离环境**

- 主程序 fmt、check、Clippy 严格检查通过，工作区 673 通过、13 忽略；SDK Rust 10 项、Python 8 项通过。插件 25 通过、2 忽略，另单独运行 `isolated_core_login` 通过；插件 Clippy、清单校验和 release 编译通过。
- Core 656 的 HTTP 重启在隔离测试中接受任务但未替换旧进程。改用宿主 Windows 组件执行器：临时实例、独立 AppData、临时令牌与随机回环监听，经 `managed_fixture` 调用经核验的官方脚本。启动、重启和停止通过。重启后服务 PID 变化，首个 Shell 会话 ID 不变，插件重新接管后仍读到先前设置的随机环境变量。没有用另开 Shell 代替保活。受限 Job 下会失去 Holder 的会话仍阻断重启。
- [隔离联调](examples/plugins/tap-code/smoke.py)：真实 Core、release 插件、CMD 和模拟手机配对/撤销。四条项目记录包括同目录两个项目、一个新目录和一个缺失目录；两次同步均绑定三条、跳过一条，第二次不重复创建。供应商变化提示重映射。合成 Codex rollout 由 Core 识别，用测试 Profile 将标记变量传至临时 CLI 替身，两次续聊只产生一个活动会话。
- 限制：宿主执行器与插件接口分层测试，未在 GPUI 真窗口点按；未操作真实服务、真实网卡或账号，未做 Claude CLI、Android/iOS 真机验证。未生成宿主发行包。图谱默认排除 examples，使用插件源码、独立测试及联调补验。

**0.2.0 · 2026-12-24 · Windows x64**

- 主程序 Clippy 全目标无警告，工作区 670 通过、12 忽略；SDK Rust 9 项和 Python 8 项通过，插件常规 21 项及单独运行的 isolated_core_login 通过，SDK 和插件 Clippy、清单检查通过。覆盖动态面板授权、选项及轮询、网卡筛选、重启影响、临时配置锁和回滚。隔离 NSIS 安装、更新、快捷方式、卸载和数据保留通过。
- [隔离脚本](examples/plugins/tap-code/smoke.py)使用 Core 656 副本、随机回环端口和 release 插件，验证实际监听报告、CMD 断线接续、丢 ACK、控制权、退出码、模拟手机扫码载荷、轮询、数字核对、授权、领取和撤销。扩展屏 GPUI 实窗使用模拟面板响应验证深浅色、紧凑窗口、展开与选择、输入确认及取消、开关、二维码倒计时与到期隐藏、Esc 和点外关闭。
- release 编译 179.04 秒，打包 34.92 秒。便携包内 EXE 与主程序产物一致且含动态面板能力，插件包文件哈希、CRC 和入口二进制比对通过。发行目录仅保留 0.2.0 插件包。
- 未对真实服务切换网卡或重启，未实测防火墙、外部 HTTPS、手机 App 或真实凭据。请参考[使用说明](examples/plugins/tap-code/README.md)另验。实验配置和运行中的安装版相互独立。

**0.1.1 · 2026-12-24 · Windows x64**

- 主程序开发版 build --locked、全目标 Clippy -D warnings、工作区测试 668 通过 / 12 忽略。插件 Clippy、14 项常规测试及单独启用的 isolated_core_login 通过。用临时目录中的 Core 656 副本、独立端口和数据验证实例归属、限期授权、登录、DPAPI、重新登录保留项目和手机地址及失效实例拒绝。未给用户的真实服务签发授权。
- [脚本](examples/plugins/tap-code/smoke.py)复测中英文连接入口、手动令牌错误、项目隔离、真实 CMD 断线重连、只读与接管、退出码、手机回环地址拦截与模拟配对、撤销。最终未签名 .fdplug 1,599,363 字节。手机真机、可达 HTTPS、真实 AI 账号未验；下级会话、设备和错误信息仍有中文文案。
- 左扩展屏临时 GPUI 测试入口，隔离安装并调用实际宿主方法。初次实窗发现宿主重定向 USERPROFILE 导致本机发现失败，改为用当前进程的用户令牌查询系统已知目录，再次打开能识别正在运行的受管实例，仅核对进程、文件与监听，没有对其登录或配对。检查深色中文、浅色英文、终端五项菜单、连接页、Esc、展开管理与停止。窄窗英文标题和版本初测截断，缩短名称后 792×566 复拍均完整。未使用真实鼠标或剪贴板。

**0.1.0 基线**

- 2026-12-24 Windows x64，宿主 1.5.4 开发版、独立插件 0.1.0、官方 Core pre-0.0.4 / server 656，协议和 API 均为 1。[重现命令](examples/plugins/tap-code/README.md#本地构建和隔离检查)。只复制服务端 EXE，临时 HOME 与数据目录、随机回环端口、测试令牌及 CMD。未使用官方桌面端、用户的服务数据或真实账号。
- 主工作区 fmt、check --tests、build --locked、全目标 Clippy -D warnings；680 项中 668 通过、12 忽略，另显式运行 SDK 终端夹具通过。SDK Rust 8、插件 Rust 12、Python SDK 8、商店 9 项通过；独立插件和 SDK Clippy 通过。SDK pack 生成未签名本地 Windows 包 1,545,749 字节；首次 release 构建 22.54 s、后续增量 3.63 s（非整应用）。
- 真实隔离 Core：错误令牌不落盘、DPAPI 文件无明文令牌、未绑定项目拒绝、Profile 默认值及历史查询、重启影响、退出清除连接。原 CMD 同 PID 同变量重接，mode con 137×39；扣住 ACK 并断开首条 WebSocket 后只补缺失输出，计数命令只执行一次；只读者及失权旧端均不能输入或终止，控制端显式结束、自然 exit 17 如实返回。隔离 Job 中 restartEnds=true，**不能承诺重启 Core 会保活**。
- 手机协议模拟：用不可达的示例域名生成二维码文本，实际请求只走回环。独立测试客户端 claim → 核对设备名和四位数字 → 批准 1 天 → collect → 访问项目 → 撤销后拒绝访问，桌面仍可用。不是 Android/iOS 真机扫码，也未验证 HTTPS 反代、长时间过期、实际移动网络。
- 左扩展屏独立 GPUI 开发测试入口：真实插件安装、启用、启动、状态栏、Esc、项目及二维码面板、启动菜单、确认、输入算式并检查 CMD 实际结果、关闭标签及停止插件后原内核会话仍在。通过宿主方法传临时值，未动系统剪贴板。初次依赖 COMSPEC 的短等待断言不稳定，改用确定性算术结果；一次面板提前消失，增加项目/失焦代次诊断后全链通过，未确定该次关闭原因。
- 单次采样，插件 release 进程从 spawn 到握手约 47 ms，开三个 CMD 到可输入分别 219/203/203 ms。GetProcessMemoryInfo 工作集：配置后 RPC 10.64 MiB、Core 21.02 MiB；三会话 RPC 10.64 MiB、Core 23.46 MiB、每个流进程 10.86–10.88 MiB。不含 GPUI、CMD/ConPTY；共享页可能重复计算，不是私有内存或长期基准。
- 未做正式应用发布、macOS 插件、真机和真实 Codex / Claude 账号联调。历史双 ID、Profile 选择和简单审批校验有单元覆盖，非真实 Hook 审批成功证据。自管 Core 下载、可信安装、升级回滚与后台托管仍未实现。按[八轮计划](docs/Tap-Code跨端终端计划.md)继续，不要自动改动已有服务。

## 通用终端后端与插件接口

- 2026-12-24 Windows x64：`cargo test --workspace --locked -- --test-threads=4` 665 通过、12 忽略。另用 SDK 生成 `demo.terminal`，将 `CLI_MANAGER_TERMINAL_FIXTURE` 指向生成的 fdplug，显式运行 `cargo test --locked --bin cli-manager sdk_terminal_fixture_roundtrip -- --ignored` 通过。工作区 fmt、check --tests、Clippy 全目标 -D warnings 通过，独立 SDK Rust 7、Python 8、商店 9 项通过；greet / console 两种 smoke 均通过。
- 真实子进程：未确认和只读工作区拒绝执行，双终端中文回显与尺寸独立，显式终止有退出码，撤销信任后拒绝继续输入。故障用例覆盖只读切换、键释放、错误握手、截断/超限帧、异常退出、主插件崩溃、队列整笔拒绝、收发阻塞时 RPC 仍可响应及停止回收。
- 左扩展屏、临时 FARDOCK_HOME、隔离开发版 GPUI 测试入口：调用真实插件安装、启用、启动、状态栏和标签菜单命令处理函数，Esc 取消不创建标签，键盘确认返回工作台；中文文本粘贴与回显、第二个标签隔离、调用分屏、关闭其中一个、停止插件、拒绝回落本地重启通过。不是系统鼠标或系统剪贴板端到端实测。随后调整插件标签默认标题、确认文案并重跑自动回归。
- 原有 Windows ConPTY、CMD 启动、PowerShell 连续输出、Codex 启动参数、链接、滚动、复制、布局与恢复走自动测试。未用真实 Codex 账号、输入法、手机、Tap Code Core 或 macOS 做联调。没有修改真实安装和配置。

## 插件平台 ⑥ · 插件宿主服务 · 2026-12-24

- Windows x64：工作区格式、check、Clippy 全目标 -D warnings 通过。首次高并发全量回归仅有既有 running_pty_keeps_snapshot_readable_until_exit 在退出时文件尚可见；Event::Exit 与后台 join 释放快照存在时序窗口。独立复跑通过，随后两次 --test-threads=4 全量均 662 通过、11 忽略，未改动终端。另显式运行 sdk_context_fixture_roundtrip 通过。
- 独立 SDK Rust 4、Python 6、离线商店 9 项通过。使用 --host 工程实际构建和打包，smoke 覆盖 greet、review、actions、preferences、copy、data。验证未声明服务、未知字段、越权目标路径、超长或多行复制被拒绝。
- 联合验收：用临时入口在左侧扩展屏启动隔离的 Release GPUI 测试宿主，调用真实插件处理函数。未签名拒绝、开发模式安装、启用、下拉键盘选择（full → brief）、启动、菜单、外部点击（GPUI 鼠标事件）、Esc、确认执行、取消复制和目录请求、设置跳转、停止及卸载均完成。未改真实剪贴板或打开文件管理器。
- 使用隔离的 CMD ConPTY 通过 --subagent-hook codex 发送合成 UserPromptSubmit、重复 PermissionRequest、Stop，经真实文件通道、任务状态机、订阅与 SDK 进程。同 PID 从中文浅色切到英文深色，Waiting 收到 2 个、Success 累计 3 个、遗漏 0，撤权后 not shared。未连接真实账号或外部模型。非正式安装版，未在 macOS、高 DPI 各档或实际 Alt+Tab 中复验。联调后对只读按钮、失效请求和记录语言做收尾并重跑编译、测试。按包清理临时宿主编译物，F 盘可用空间增加约 49 MiB，本地忽略的本轮 QA 工程约 6.9 MiB。

## 插件平台 ⑤ · 插件 Hook 事件 · 2026-12-24

Windows：插件模块 38 通过、3 忽略，Clippy 通过。另用生成的独立原生进程验证两条短时事件合并送达、重复轮询不重发、撤权清理和必需授权停进程。真实桥接回调与界面留到联合验证。

## 插件平台 ④ · 插件设置表单 · 2026-12-24

Windows 插件模块测试 35 通过、3 忽略；另跑独立 SDK 实例验证非法步长拒绝、变更数据真实传入进程、恢复默认；写盘重读、升级保留及授权隔离有回归测试。SDK Rust 3、Python 6、商店 9 通过。

## 插件平台 ③ · 插件菜单和确认 · 2026-12-24

Windows：插件模块测试覆盖未确认命令拒绝与确认后执行；SDK Python 校验确认字段。实窗交互留在第六轮统一验证。

## 插件平台 ② · 2026-12-24

- Windows：工作区 fmt --check、check --workspace --tests、Clippy 全目标 -D warnings 通过；完整测试 655 通过、11 忽略。另显式执行 sdk_context_fixture_roundtrip，通过原生进程语言与主题热更新、重复快照、命令与设置、可选授权和必需授权（未授权拒启、撤销停进程）。覆盖旧 v1 进程、缺译回退、翻译与图标白名单、文件及终端菜单、状态栏和搜索。
- 独立 SDK Rust 测试 3、Python 测试 5、商店离线测试 9 通过；SDK fmt、Clippy、--host 示例 smoke 和 pack 通过。系统 Python 的 -I 隔离模式不可见用户安装的 cryptography，商店测试改用普通 Python -B，未联网或发布。
- 通过临时测试入口驱动当前 GPUI 源码，在左侧扩展屏、隔离 FARDOCK_HOME 实测：未签名拒绝 → 开发者模式 → 预览、安装、启用、启动 → 中文浅色（#0969da，未共享）→ 授权、切换英文深色（#d28376，Idle）→ 撤销、停止、卸载。切换前后同 PID，状态栏从「宿主信息」变为 Host info。操作调用界面实际处理函数，非人工点击；双屏截图坐标偏移，已删除截偏图片，不据此判断视觉细节。未验证 macOS、真实市场发布、所有 DPI 或输入法。
- 清理时批量递归删除被拦截，已用 Cargo 按临时工程清理编译物，F 盘可用空间增加约 531 MiB；本地忽略的三个临时测试工程约 6.6 MiB 未清理。不改桌宠和真实安装。

## 插件平台 ① · 2026-12-24

- Windows：工作区 check（含 tests）、格式化及 Clippy 全目标 -D warnings；插件测试 30 通过、3 忽略。另用独立 SDK 生成 --host 原生示例，smoke、pack 后显式运行 sdk_context_fixture_roundtrip，通过真实安装、启用、启动、未授权隔离、只读拒绝、授权后状态传递、撤销和卸载。SDK Rust 3、Python 4 测试通过。
- 仅验证宿主授权边界，不提供原生沙箱。未替用户安装，未测试 macOS；实窗与全量回归在第二轮合并核对。

## [桌面宠物 0.2.0 · Codex 格式](examples/plugins/desktop-pet/README.md) · 2026-12-24

- Windows x64 工作区 fmt、check、Clippy 严格检查和 Release 构建通过，652 项通过、10 项忽略；另单独运行忽略的 `codex_pet_plugin_end_to_end`，实际经宿主安装本地 0.2.0 包、在左侧扩展屏启动、配置、发状态、Ping、调用命令、重启、禁用和卸载，保留存储。独立 SDK 的 Rust / Python 各 3 项通过。
- 插件独立测试 5 项及扩展屏实窗 1 项通过；覆盖合成 V1/V2 图集、透明边界、帧率、ZIP 外层目录、同 ID 确认、失败不覆盖、重开与外部目录只读。额外用打包二进制加载合成 V2 WebP，检查自有窗口中心像素，空闲/工作/等待/成功/失败分别命中 0/7/6/8/5 行。SDK 及插件 Clippy 通过。
- 本轮只生成 .fdplug 和本地 Release 可执行文件，不替换安装包。没有试用用户真实数据、第三方站点的实际下载包或在线模型；未手工点击系统文件选择器和菜单。仅测试 Windows x64，未实现 .clipet。回退可在管理页停用并回退同源插件，外部资源不变。

## [本地安装与开发者信任](docs/本地插件.md#开发者与信任) · 2026-12-24

- Windows x64 普通构建（未设置市场公钥）：fmt、check、Clippy 严格检查通过，工作区测试 650 通过、9 忽略。覆盖本地公钥和开发者模式持久化、只读拒绝、签名损坏和移除、市场密钥隔离、回退、停用及撤销后卸载。小橘独立测试 2 通过、1 忽略。
- 在当前源码的隔离 GPUI 驱动中使用扩展屏，验证窄窗中英、浅深色、开发者模式确认、SDK 未签名小橘安装与启用、启动、喂鱼、隐藏/显示、重启、关闭开发者模式后阻止运行且撤下状态栏入口、保留数据卸载。驱动直接调用视图动作，没替用户安装，没操作系统剪贴板或手点选包。
- 1.5.4 Windows x64 构建 87.36 秒、打包 17.98 秒。安装包、便携包校验及隔离安装/升级/快捷方式/卸载保留数据回归通过。未配置正式签名或部署市场，未在 macOS 实机验证。旧应用不识别新注册表来源字段，降级前按上方文档备份并恢复匹配的插件目录。

## [小橘 · Mikan](examples/plugins/desktop-pet/README.md) · 2026-12-24

- Windows x64 独立插件测试 3 项通过，包含扩展屏实窗回归。初测发现首次启动误调用显隐切换，握手成功但窗口隐藏；改为明确显示，再验证首帧可见且不抢焦点、三档缩放和休眠状态转换。
- 使用一次性开发签名、隔离数据和宿主源码副本，实际检查错误公钥拒绝、安装默认禁用、启用、启动、Ping、喂鱼、摸摸、打盹、唤醒、显隐、切换大小、窗口右键消息、重启保留位置与大小、禁用和运行中卸载。扩展屏首次宽 128 像素；一次重启后进程内存采样约 7.5 MiB，不代表上限。
- 未替用户安装、未配置正式密钥或发布。未用物理鼠标跨屏拖动，未验证召回至主屏，不支持 macOS。

## Codex 切换会话后的实时统计 · 2026-12-27

- Windows x64，隔离工作区和 CLI Home，真实 Codex 0.180.0，模型响应和 Token 数由本机回环服务提供。用窗口消息在同一终端输入命令，核对 Hook、原生日志和侧栏。该版本的 `/clean` 显示停止后台终端，后续提问仍用原 ID。`/clear` 后首次提问才上报新 ID。修复前新日志已累计 11,110 Token，侧栏仍显示旧 ID 和 4.4K。
- 修复后中文窗口从 1.1K 切到新 ID 的 3.3K，再提问增至 8.9K，消息数从 2 增至 4。关闭子任务分屏、缺少 `SessionStart` 分别复测通过。英文窗口同时关闭分屏且只装提问和结束 Hook，`/clean` 后继续累计，`/clear` 后提问切到新 ID，消息数从 4 回到 2。
- 单测覆盖同标签换绑、其他通道隔离、手动关联、已知子任务、旧事件迟到和跨采样消息去重。格式、工作区检查、开发构建和全目标 Clippy 完成，729 项测试通过、13 项忽略。工具链间歇输出 R6016 和 rustc 重试提示，各命令最终退出码为 0。Clippy 有 7 个既有警告。未测真实账号、WSL 和 macOS。

## 历史索引与用量统计复用 · 2026-12-27

- Windows x64，`cargo test benchmark_history_report -- --ignored --nocapture`，未优化的 test 构建。每轮从磁盘复核索引并统计，不复用内存数据，不含渲染。4 个合成 Codex 文件共 34,022,356 字节，首次索引从 190.0 ms 降至 100.8 ms，含汇总从 336.3 ms 降至 302.0 ms。随后两次含汇总从 148.3 / 150.8 ms 降至 4.6 / 3.7 ms，每次 4 条请求、4,400 Token。另测 512 个小文件共 4,378,112 字节，首次含汇总 558.1 ms，随后两次 117.9 / 116.1 ms。未测发行版、真实用户日志、WSL 和 macOS。
- 8,192 条合成索引超过 8 MiB，原实现写入报 `Invalid key length`，修复后回读成功，凭据原上限不变。回归覆盖缓存损坏、替换同大小同时间戳文件、取消、删除、项目更名、请求计时和 Claude 追加去重。索引格式与工作区版本不变，旧版忽略 `events.bin`，回退时可退出应用后移除两份可重建的缓存。
- 隔离开发版窗口，通过定向窗口消息检查中文浅色和英文深色。新增文件后手动刷新，48 个会话增至 49 个。重启后仍为 53.9K Token、$0.110，两个缓存文件未重写。移走合成目录后出现空态，恢复并刷新时显示 29 / 49，随后自动汇总。在历史会话中进入统计，再新增一份没有用量的记录，刷新后共 50 个会话，返回列表可见新记录并保留原选择。
- 在 `7aad5d11` 上仅叠加本次源码，格式、工作区检查、开发构建通过。最终默认并发测试有一个 Git 暂存用例报 `NoRepository`，单独重跑通过，`cargo test --workspace -- --test-threads=4` 全量 725 通过、13 忽略，另单独运行上述计时用例。Clippy 全目标检查完成，仍有 7 个既有警告。工具链启动间歇输出 R6016 和 rustc 重试提示，核对了编译和测试的退出码与实际结果。

## 终端侧栏 CPU 小猫 · 2026-12-26

- 对照主分支 CliCat、CpuCatIndicator 和 terminal-actions-panes.css。使用 GPUI 画布重绘，保留现有共享 CPU 采样。跑动按原版分步，尾巴用余弦近似缓动，普通模式上限从 20 提至 60 FPS，低内存模式从 8 提至 30 FPS。
- 调帧后在两个隔离 Windows 窗口分别核对普通和低内存模式，均看到跑姿变化，点击可打开资源页。格式、构建、工作区检查及 CPU 小猫专项测试通过。未测持续帧率。
- Windows 独立测试窗口实测小猫开启且监控按钮关闭，核对实心造型、不同跑动帧、CPU 悬停读数、点击开关面板和选中底色。反向配置确认只显示监控按钮。变色阈值和周期由单测覆盖，未实测持续高负载和 macOS。
- 工作区 709 项通过、12 项忽略。检查和开发构建通过，Clippy 有 7 个既有警告。

## 系统资源 · 2026-12-26

- 对照本地 `origin/master` 的 `f7dcaa76`，核对 SystemResourcesPanel、useSystemResources 与系统采样实现。沿用 GPUI 工作区单一采样器与状态栏节流，切页保留 48 个历史点。可用内存包含空闲页，环图只将剩余部分计入灰色扇区。磁盘按卷汇总，共享存储池可能重复计算容量。
- Windows 独立 FARDOCK_HOME，从工具栏进入中文深色和英文浅色实窗。核对 12 核 / 24 线程、展开与收起、内存四项、上下行趋势和累计、磁盘汇总、GPU 均值与峰值、前五进程图标与 PID。英文窗口点击刷新、切换统计再返回，历史仍在。未覆盖 macOS、剪贴板实写、跨日实等和设备缺失实机。跨日、计数回退、暂停恢复与内存图分段有自动测试。
- fmt、check、开发构建通过。全量测试中 UTF-16 文件写入用例一次出现 WriteFailed，单测重跑通过，工作区用 4 个测试线程复测 708 通过、12 忽略。Clippy 完成，7 个既有警告在编辑器、历史报告和实时统计代码中。

## Git 历史配色 · 2026-12-26

- Windows 200% 缩放，独立 FARDOCK_HOME 和临时 Git 仓库。中文浅色应用配黑色终端、英文深色应用配自定义米色终端，均从右栏打开历史，核对分支、提交列表、搜索框和详情。英文场景还验证了搜索无匹配和关闭后回到变更。
- 格式检查、开发构建、工作区检查通过，Git 测试 24 项通过。未验证面板打开时实时切换主题。

## 实时统计完整长图 · 2026-12-26

- Windows x64：格式检查和开发构建通过。`cargo test --workspace` 706 通过、0 失败、12 忽略。Clippy 剩 7 条警告，均不是本次引入。
- 单元测试覆盖小数缩放下的取整、空面板和超出上限、旧帧与未画完的帧不写入剪贴板，以及裁剪后的图片方向和不透明度。
- 隔离数据目录启动调试版，200% 缩放单屏，从剪贴板导出长图逐张核对，9 张卡片均完整。浅色中文：未打开终端，以及关联合成 Claude 会话并滚到中段后截图（540 × 3575 像素），滚动位置不变。深色英文：未打开终端。18 号字、独立面板、浅色窗口配深色皮肤：换行和省略与面板一致。
- 从点击到写入剪贴板约 150–220 ms。用于绘制的临时窗口全程不可见，前台窗口没有变化，结束后无残留；60 ms 间隔连点 6 次，同时最多一个临时窗口。截图中途收到关闭消息时，截图照常完成并弹出退出确认。直接关闭主窗口和在确认框点「退出」，进程均正常结束。鼠标由窗口消息模拟。
- 未核对 100%、125% 等其他缩放、多显示器不同缩放、粘贴到微信等程序，也未在界面上触发「统计长图过大」。macOS 没有此按钮。

## 终端 Powerline 分隔符 · 2026-12-26

- Windows x64：格式检查和开发构建通过。`cargo test --workspace` 707 通过、0 失败、12 忽略；此前一轮与 Clippy 并行时，`refuses_binary_oversized_and_unbounded_preview_rows` 因临时文件拒绝访问失败一次，单独重跑 3 次和之后的全量均通过。Clippy 剩 7 条警告，均不在改动文件中。
- 隔离数据目录启动调试版，200% 缩放、Cascadia Code。14 和 17 号字下核对 U+E0B0–U+E0BF 共 16 个分隔符、相邻底色拼接、下划线、反色和中文混排；14 号字逐像素确认拼接处无细缝。「设置 → 状态栏」的 Powerline 预览正常。
- 未核对 100%、125% 等其他缩放和 macOS。U+E0A0 一类的分支、锁形图标及 Nerd Font 图标仍取决于所选字体。

## 费用与用量统计概览改版 · 2026-12-26

- Windows x64：格式检查和开发构建通过。`cargo test --workspace` 706 通过、0 失败、12 忽略，运行时工作区还含费用三位小数和统计截图剪贴板两组改动，未单独检出本次改动复测。Clippy 剩 7 条警告，均不是本次引入。
- 单元测试覆盖时段选中、模型精确与模糊筛选、按日周月年分组、上期区间与记录不完整时不对比、变化文案、坐标轴刻度取整和「其余 N 项」合并。
- 隔离数据目录启动调试版，用合成的 Claude 和 Codex 日志截图核对。浅色中文与深色英文；三列宽窗、常规窗口、最窄窗口 820 × 540，以及加宽侧栏后指标排成两行；日、近 7 天、月、年、自定义；趋势悬停与点选、热力图点选、排行筛选与取消、合并行悬停、空结果清除条件、会话明细展开、请求日志页。鼠标由窗口消息模拟。
- 5 万条合成事件聚合一次，优化编译约 10 ms，未优化约 80 ms。只计聚合，不含读日志和绘制。
- 未核对真实账号数据、其余配色的实际界面和 macOS。

## 费用金额统一三位小数 · 2026-12-26

- Windows x64，单独检出本次改动：格式检查和开发构建通过，Clippy 没有新增提示。`cargo test --workspace` 698 通过、0 失败、12 忽略。
- 单元测试覆盖三位小数的四舍五入、零值，以及不足 $0.001 的非零金额显示为「<$0.001」。
- 隔离数据目录启动调试版并截图核对，浅色中文和深色英文各一份。合成 Claude 会话含一个有价模型（9.1997178 美元）和一个缺价模型，关联终端后「Token 用量」卡片显示 $9.200，不再出现「部分记录或定价缺失」。「今日项目用量」、底栏今日费用与会话费用、历史会话「上下文」分段、用量统计概览同为 $9.200。模型价格页只看了浅色中文，请求日志只看了深色英文。鼠标由窗口消息模拟。
- 未在界面上核对模型价格试算、Claude 状态行预览和「<$0.001」，未核对真实账号会话和 macOS。

## 会话历史正文划选复制 · 2026-12-26

- Windows x64，单独检出本次改动：格式检查和开发构建通过，Clippy 在改动的文件中没有提示。`cargo test --workspace` 697 通过、0 失败、12 忽略。
- 单元测试覆盖倒序与反向拖选、跨消息取字、选区端点落在段落或消息边界时不多出换行、所在页被淘汰时取消选区、选区与搜索高亮叠加，以及 24 套配色下选中文字的对比度。
- 隔离数据目录启动调试版，用合成 Claude 会话操作，逐次比对剪贴板文字。浅色中文：自动换行处拖选、跨消息拖选、双击、三击、Shift + 单击、拖到窗口下方自动滚动、按住时滚轮、消息复制按钮，以及「变更」「工具」分段；从第 1 条连续拖过 160 条的分页边界，复制的 227 条编号无缺漏。深色英文：倒序跨消息、「原文」分段、会话内搜索命中时的显示、搜索框全选后 Ctrl+C 仍复制搜索词、切换排序后选区取消、未收到松开事件时停止扩展。鼠标和按键由窗口消息模拟。
- 未核对「过程」「画布」「子任务」分段的实际界面、真实账号会话和 macOS。

## 分段选项选中样式 · 2026-12-26

- Windows x64：格式检查和开发构建通过，Clippy 在改动的文件中没有提示。`cargo test --workspace` 正常跑完时 690 通过、0 失败、12 忽略。13 次运行中有 2 次在约 150 项时以堆损坏（0xc0000374）退出，首次改动前的 17:28 也有同样的崩溃记录。两次退出时配色和设置页测试都未开始，`artwork::tests::artwork_renders_with_gpui` 正在运行，但它单独跑 25 次没有失败，原因未确认。
- 单独检出本次提交：正常跑完时 689 通过、0 失败、12 忽略。另有一次同样的堆损坏退出，一次 `files::text_buffer` 的 GBK 保存测试因临时文件「拒绝访问」失败，该组单独跑 25 次没有失败。
- 单元测试对 24 套配色，在窗口、侧栏、面板和浮起四种底色上检查底槽、滑块和文字的对比度。
- 隔离数据目录启动调试版并截图核对。浅色中文：Git 面板、Hook、通用、终端分屏、快捷键、命令模板、供应商目录与配置预览、模型价格、代理。深色英文：通用、终端分屏与主题库、快捷键、状态栏、代理、Markdown 预览、历史会话页签（宽窗和窄窗）与画布筛选、供应商侧栏与配置预览。鼠标由窗口消息模拟。
- 未核对命令模板快捷面板、其余配色的实际界面和 macOS。

## 实时统计工具调用分组 · 2026-12-26

- Windows x64：格式检查和开发构建通过。只含本次改动的独立检出运行 `cargo test --workspace`，688 通过、0 失败、12 忽略。在当时的工作区直接运行测试程序 4 次，其中 1 次中途以堆损坏（0xc0000374）退出，其余 3 次全部通过；系统事件日志显示测试程序在本次改动前已有同样的崩溃，原因未查明。严格 Clippy 未通过，报错都在本次未改动的代码（`src/session_history/report*` 和 `live.rs` 的 `cache_rate`）。
- 单元测试覆盖 Claude 与 Codex 的三组归类、同一编号跨两次增量采样只计一次、超过 1 MiB 的工具记录不误报「部分记录或定价缺失」。
- 隔离数据目录启动调试版，用合成日志手动关联会话并截图核对：深色中文配 Codex 会话，浅色英文配 Claude 会话。空状态、分组、次数、长名称截断和 MCP 悬停提示正常。鼠标由窗口消息模拟。
- 未用真实账号会话核对界面，未验证通过 Hook 自动关联的标签和 macOS。

## 费用与用量统计扫描

- 2026-12-26 Windows 本地运行 `cargo test benchmark_usage_scan -- --ignored --nocapture`。未优化的 test 构建，临时 Codex 日志 34,021,500 字节，4096 条工具输出后接一条用量记录。三次 `scan_dataset` 中位耗时从 479.5 ms 降至 143.0 ms，每次均得到一条记录、1100 Token。计时包含打开文件和汇总，不含历史索引或界面渲染，未测发行版与真实用户日志。

## Windows 终端兼容修复

- 2026-12-26 在 Windows x64 Build 22631 上用隔离工作区、独立 Codex Home 和回环地址启动 Codex 0.180.0。使用相同的 180 行合成会话，默认启用时确认实际加载了随附的 `conpty.dll`，宿主为同一目录的 `OpenConsole.exe`。GPUI 窗口可以滚轮上翻、点轨道至第 000 行、点回底至第 179 行，中文空格路径也通过。关闭开关保存后重启，切回系统 `conhost.exe`，仍传 `--no-alt-screen`，只能看到末尾约一屏。
- 单独执行 `cargo test --locked codex_resume_preserves_scrollback -- --ignored --nocapture`，普通屏历史 170 行，逐行核对 000–179 的顺序与数量，上翻后可回底。替换隔离目录的宿主为无效文件后，随附运行时未加载，Codex 仍可启动，设置页提示回退。已核对简中和英文设置入口。
- 格式、工作区检查、开发构建通过。全量测试 684 通过、11 忽略，包含 CMD、PowerShell、并发首次加载、缓存校验和短命令输出。改动前可复现的 `conpty_forwards_each_target_as_one_argument_to_local_test_shims` 在新版运行时下通过。Clippy 完成，10 条既有警告在统计和侧栏模块。构建工具曾报告 R6016 和编译器重试，最终命令均成功。
- 主分支 `f7dcaa76` 的六个运行时文件均已核对 SHA-256 和 Microsoft Corporation 签名。开发版 EXE 只嵌入 x64 文件对，第三方许可生成检查通过。未构建安装包或便携 ZIP，未实测其他架构、macOS、WSL 或在线模型交互，未做性能基准。

## Codex 实时统计通道 · 2026-12-26

- Windows x64、Codex 0.180.0。日志有用量事件，标签进程通道有效，共享服务仍持有失效通道，Hook 诊断出现 Expired。新建和续聊参数回归测试先失败后通过，覆盖重复参数、远程连接、无 Hook 和 Claude。
- 单独运行 `cargo test codex_tab_channel_roundtrip -- --ignored`，两个真实 Codex 进程共用隔离 Home，使用回环地址和合成 Hook，分别收到各自的 UserPromptSubmit 通道标记。未验证真实账号窗口、旧版 Codex、WSL 或 macOS。
- 格式和工作区检查通过，Clippy 完成并报告 10 条警告。全量测试 680 通过、10 忽略、1 失败，既有 `conpty_forwards_each_target_as_one_argument_to_local_test_shims` 未读到预期输出，该测试绕过本次修改的启动参数配置。

## 文件编辑器跟随终端配色 · 2026-12-26

- Windows x64：格式检查和开发构建通过。测试 679 通过、1 失败、9 忽略，失败的 `conpty_forwards_each_target_as_one_argument_to_local_test_shims` 改动前已存在。严格 Clippy 未通过，报错都在尚未完成的 `src/session_history/report*`，本次改动的文件无告警。
- 隔离数据目录启动两个调试版并截图核对：浅色应用配 Campbell、深色应用配 Solarized Light。标签条、正文、选区、当前行、缩略图、查找栏和 Markdown 预览均跟随终端配色，代码高亮随终端底色深浅切换。鼠标由窗口消息模拟。
- 图片预览、跟随应用配色的终端、自定义终端底色与文字色、macOS 未验证。

## 取消时间轴、上下文构成、滚动条显隐与项目多开 · 2026-12-25

- Windows x64：开发构建通过；严格 Clippy 仅剩已放行的 `manual-checked-ops`。测试 638 通过、2 失败、9 忽略。`conpty_forwards_each_target_as_one_argument_to_local_test_shims` 改动前已失败；`running_pty_keeps_snapshot_readable_until_exit` 为原有竞态，交替单独运行时改动前 4 次失败 2 次，改动后 4 次失败 1 次。
- 隔离数据目录启动调试版并截图核对：带旧时间轴字段的配置正常读取，时间轴入口消失；项目列表与终端滚动条静止时隐藏、滚动时出现、停止后消失；连点三次播放按钮打开三个同项目标签；“上下文构成”默认位于“模型与上下文”之后。鼠标与键盘由窗口消息模拟。
- “上下文构成”的解析只有单元测试，界面只核对了空状态，未用真实 Codex、Claude 会话核对数据、悬停和展开。置顶区滚动条、折叠侧栏弹出层、浅色主题与 macOS 未验证。

## 底栏应用内存对齐原版 · 2026-12-25

- Windows x64：严格 Clippy（放行 `manual-checked-ops`）和开发构建通过；测试 626 通过、0 失败、9 忽略，另跳过改动前已失败的 `conpty_forwards_each_target_as_one_argument_to_local_test_shims`。
- 隔离数据目录与临时探针构建中截图核对深色终端下的悬浮卡、优化后的绿色回收量、冷却提示和上次结果。一个真实孤儿进程被识别并结束，子进程计入终端进程且未被结束。悬停和点击由代码触发；物理鼠标、优化中的旋转图标、浅色终端主题与 macOS 未验证。

## 旧版 CLI-Manager 导入补全与同目录项目 · 2026-12-24

- Windows x64：Rust 1.100.1 格式、锁定工作区检查、严格 Clippy、工作区构建通过。隔离测试目录中的全量工作区测试 612 通过、9 忽略。
- 合成五项目同目录数据库覆盖重导时已有 1 项、补入 4 项，五项分别保存，关联模板分别保留，重命名后重启再导新增 0。综合用例覆盖偏好保留与替换、模型价格、供应商绑定、代理与密钥本机加密、忽略路径各自归属、非法供应商对象和智能命名映射。
- 隔离 Windows GPUI 窗口使用旧版数据副本导入五项目，预览显示项目 5、目录 1、模型价格 1 和两条各自归属的忽略路径。设置覆盖与保留切换可重新预览，重导项目和价格新增 0，工作台显示 CLI-M 下五项。仅操作合成数据和隔离配置，没有连接或修改安装版进程，也没有使用真实账号密钥。
- 测试首次运行时，一个 Git reader 用例从其临时目录发现测试目录外的仓库。改在隔离测试根目录重跑后全量通过。macOS 未运行。

## 移除内置 SSH · 2026-12-24

- Windows x64：格式、锁定依赖检查、严格 Clippy 通过。工作区 648 通过、9 忽略。覆盖旧主机与项目绑定回写、同目录本地项目独立选择、跳过旧远程标签及本地会话恢复。
- 扩展屏隔离 GPUI 窗口检查设置导航、插件页、新建项目、代理 Tab 聚焦和 URL 输入拆分。模拟旧 SSH 项目，确认启动不创建标签、编辑不打开本地表单并显示保留配置提示。未连接远程主机，未用真实工作区；macOS 仅更新源码和 CI 测试选择，未运行。

## [设置内插件管理](docs/本地插件.md) · 2026-12-24

- Windows x64：工作区测试 650 通过、9 忽略，格式、锁定依赖检查、严格 Clippy 通过。覆盖默认标签、下拉键盘操作和可信缓存恢复。
- 扩展屏隔离 GPUI 实窗验证深浅主题、中英文与窄窗口。通过视图动作检查空态、下拉、搜索筛选、详情返回、离开后重进默认显示已安装。用 Example · Focus 验证安装 1.0.0、启用、状态栏操作、升级 1.1.0 后禁用及回退。目录路径由测试注入，未验证物理鼠标和系统文件对话框。
- 1.5.4 Windows x64 安装包与便携包完整性检查通过。使用替代程序隔离验证安装、资源管理器入口、升级、快捷方式和卸载保留数据。未配置正式市场公钥、未发布在线目录；本轮未在 macOS 验证。

## [插件审核与发布](plugin-store/README.md)第六轮 · 2026-12-23

- Windows 本地发布测试 8 项通过，使用临时密钥与模拟 GitHub 接口，包含额外文件、未审核内容、目标缺失、撤销、相同版本内容替换、分支变化、首次发布、回读不一致及固定目录替换失败时的恢复。SDK 打包声明式专注标记 → 临时签名 → Rust 宿主读取真实索引和包 → 安装、启用、卸载通过。实际提交先放 SDK 以便发布脚本直接复用。
- 两份工作流 YAML 解析并检查仓库条件、私钥与写权限分离。未运行 Actions、配置正式密钥或部署审批规则，未发布 GitHub Releases，真实签名发布和跨平台矩阵待个人仓库验收。

## [独立 SDK](plugin-sdk/README.md)第七轮 · 2026-12-23

- Windows：SDK 独立工作区 Rust 2 项、Python 3 项、格式及严格 Clippy 通过，三类工程均生成并打包。原生示例通过 SDK smoke；临时签名包另由隔离宿主实际安装、启用、启动、Ping、执行命令，切换 compact 后核对返回变化，运行中卸载并验证注册表为空。未在 macOS 运行示例。

## [插件在线目录与代理](docs/本地插件.md#在线目录与代理)第五轮 · 2026-12-23

- Windows x64：工作区 649 通过、9 忽略；另单独执行 1 个跨发布脚本的手动集成用例通过。格式、锁定依赖检查、严格 Clippy、调试构建通过。覆盖下载域名与单跳限制、坏包、伪造索引、缺公钥、取消、离线缓存修复、撤销跨重启生效及回放保护。
- 系统 curl 实际连接本机测试代理，核对 HTTPS CONNECT、绕过直达本机、失败不泄露认证、超限和取消。Windows 清空环境后 Winsock 最初无法连接，按系统 API 取得目录补回 SystemRoot 后通过。全局代理快照不受单个 Agent 覆盖；未用真实账号或公网代理联测。
- 扩展屏隔离 GPUI 窗口，测试副本将网络响应替换为临时签名的真实目录和包，走市场动作、验签、预览、确认安装、启用、状态栏切换、中英文离线提示及卸载。验证了状态与渲染，不等同于物理鼠标逐项点击或 GitHub 实网测试。未在 macOS 实机验证。

## [插件扩展点与本地市场](docs/本地插件.md#本地市场)第三、四轮 · 2026-12-23

- Windows x64：第三轮 14 项专项通过；第四轮合入后工作区 639 通过、8 忽略，包含 25 项插件及市场测试。格式、锁定依赖检查、严格 Clippy 和调试构建通过。真实示例含两版声明式 Focus、资源包 Colors 及签名原生 Hello。
- 扩展屏、隔离数据目录的 GPUI 验收副本：从选目录后的处理入口扫描四个包，核对中英文探索、中文搜索、详情、安装 1.0.0、启用、状态栏从休息切到专注、更新到 1.1.0、回退到 1.0.0、原生响应及重启更换 PID、停止后移除入口。测试驱动直接调用业务动作；没有逐项手点系统选择器、右键菜单与确认按钮。补充的截图校验及数据统计有单测，未逐项实窗验收。
- Windows 曾在进程退出后写入 EXE 报 1224，及运行中卸载偶发拒绝访问。改成首次执行前替换文件验证 SHA-256 拒绝、再恢复启动；卸载释放采样句柄，对短时文件占用做有限重试，不重试完整性错误或注册表提交。最终工作区通过后，签名原生安装、重启、运行中卸载用例额外串行通过 6 次。
- 未实测 macOS，未触发远端检查。只用本地目录发现包，无在线下载、自动更新或官方认证。

## [本地插件](docs/本地插件.md)第一、二轮 · 2026-12-23

- Windows x64：格式、锁定依赖的工作区检查、全量测试（627 通过、8 忽略）与严格 Clippy 通过。13 个插件测试覆盖归档冲突、签名和篡改、升级写入冲突、重启恢复、只读限制、真实进程握手、超时、断连及子进程回收。调试构建与依赖许可清单生成通过。
- 隔离工作区、扩展屏 GPUI 验收副本：将真实包路径送入选包后的处理入口，核对坏包提示、中英文安装预览、取消、安装、启用、运行 PID、IPC 返回 pong、停止和再次启动、禁用、确认卸载、离页仍运行及退出后无示例进程残留。短坏包原先显示 Windows 错误 131，增加长度检查后复测显示包不完整。
- 未手动操作系统选文件对话框，未在 macOS 执行。演示使用临时签名公钥，不是正式签名配置。未打包或触发远端检查。

## 实时子代理独立关闭 P0 · 2026-12-23

- 先在旧实现复现：同一父会话有五个子任务，四个结束，选择其中一个后推进至 60 秒，未移除任何标签。修复后按 ID 独立计时，复测通过。覆盖不同截止时间、重复 Stop、关闭通知自动关闭后的 10 秒回退、历史与实时列表、迟到扫描、同 ID 再启动、切换与拖动。
- Windows 扩展屏隔离 GPUI 窗口，临时数据目录、CMD 主终端、合成 Codex JSONL，向窗格注入停止信号。设置 5 秒，选中 Galileo、进入阅读并调整分屏后，观察到 5 个标签 → 仅 Lorentz → 面板关闭并释放阅读焦点。未使用真实 CLI 派发或实机验证 Mac。无数据迁移，不改原始日志。
- `cargo fmt --all -- --check`、`cargo check --locked --workspace`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo build --locked` 通过。`cargo test --locked --workspace` 614 通过、8 忽略。已移除本次临时验收副本、测试数据及专用构建产物。

## 长会话用量统计 · 2026-12-23

- Windows：`cargo fmt --all -- --check`、`cargo check --locked --workspace`、`cargo clippy --locked --workspace --all-targets` 通过；`cargo test --locked --workspace` 611 通过、8 忽略。合成用例覆盖超过 128 MiB、跨日、半行追加、枚举后追加、替换、损坏缓存、错会话拒绝、刷新失败隔离。
- 另单跑忽略项 `local_daily_rollout_probe`：用显式指定的本机 Codex 来源只读核对，临时目录内重开 SQLite，冷/热两次均计入两份大记录，无跳过、计数一致，无部分统计标记。仅测试统计链路，未在安装版或 macOS 图形界面验收。
- 不迁移工作区。退出后可单独移除数据目录的 `history-cache/usage-v1.sqlite` 重建；旧版本不依赖该文件。

## 合并旧版导入与 Hook 更新 · 2026-12-22

- 合并 `c26430d` 与 `c06f9ab`：旧版导入、OpenCode 会话与 Codex 目标共用系统 SQLite 只读连接，历史读取保留文件和附属文件校验。确认弹窗保留导入与 Hook 安装、修复的非删除样式。首次严格 Clippy 命中五处相同行高表达式，等值改为 1 rem。
- Windows 格式、工作区检查、严格 Clippy、调试构建通过。全量 606 通过、7 忽略，另跑 2 项实际程序 Hook 回调通过。Apple Silicon 隔离副本全目标交叉类型检查通过。未对真实工作区执行导入，未复测合并后弹窗实窗，未重打安装包。

## 终端网页链接 · 2026-12-22

- 对照 CLI-Manager 的 `useXTermController.ts` 和 `xTermLinks.ts`：Ctrl + 左键处理 OSC 8 与普通网址。对比指针提交 `85fb8ea` 前后，GPUI 终端均只有选区和鼠标上报，没有宿主网页跳转。新增 HTTP(S) 命中与松开复核，不处理文件协议。纯文本只拼接终端软换行，不猜测应用硬换行或省略的内容。
- Windows 扩展屏临时 GPUI 窗口，CMD 和 Python 通过 ConPTY 输出带查询参数的网址和 OSC 8 标题。用定向鼠标事件核对手形、下划线、普通正文箭头、拖选 I 型、普通单击不跳转和 Ctrl 单击目标，另测双窗格移出松开。初测首行图标遮住相邻字，改为只在空白格绘制后复核。探针只将系统打开调用替换为记录目标，没有打开用户浏览器。
- Windows 工作区格式、检查、严格 Clippy 通过，594 通过、7 忽略。单测含回滚与软换行、中文宽字符、Markdown 尾标点、隐藏文本、非法协议和拖回原位。沿用隔离构建适配的 Apple Silicon 全目标交叉类型检查通过，未在 Mac 实窗或真实 LLM 会话验收。

## 其余五种 CLI 的 Hook P1 · 2026-12-22

- 参照原版 `features/hooks/client.rs` 的同一事件重试。GPUI 只对原子入队前的临时失败等待 80 ms 再试一次，不重跑命令或 Pi 生命周期。Antigravity 先回应，读取限 600 ms，观察流程总等待仍限 800 ms。通道已禁用、不归本应用或无法确定来源时不写入其他 CLI 的状态。
- 在应用数据目录分开保存 `.{claude,codex,kimi,pi,grok,agy}-hook-status.json`，沿用 Codex 格式。只记时间、枚举事件和结果，不记路径、会话、原始错误或内容。按规则过滤不算失败。并发或不可写时可能漏记，不作审计日志。旧版忽略新增文件，回退无需还原原生配置。
- Windows x64：工作区格式、检查、调试构建、严格 Clippy 通过，590 通过、7 忽略。另跑 `mac_hook_binary_roundtrip` 筛选的两个跨平台忽略项通过。以临时数据目录、托管通道和调试程序执行新生成的 Claude、Kimi、Grok、Antigravity 命令，覆盖非法输入后恢复、事件类型和脱敏状态。Node 22.19 加载实际生成的 Pi 扩展，模拟重复启动和结束，收到一次启动、运行和完成。并非真实账号或五款 CLI 端到端测试。
- 单独验证四种旧命令、Grok 过滤、Pi 队满及超限、Antigravity 超限与输入阻塞。保持输入管道打开时本次测得约 125 ms 收到响应、750 ms 退出，记录输入超时且未入队。扩展屏隔离 GPUI 窗口核对中文 Pi 成功和上次失败并列、英文 Kimi 空态与失效通道刷新。
- Apple Silicon 沿用 Codex P0 的隔离适配，应用源码一致，全目标交叉类型检查通过。工作流 YAML 和打包脚本 Bash 语法通过。个人仓库 Mac 测试和签名后移动应用副本的检查已接入新增用例。未推送、运行 Actions、生成 DMG 或在 Mac / WSL 实测。

## 其余五种 CLI 的 Hook P0 · 2026-12-22

- 参照 CLI-Manager `befe1c59` 的 Hook 设置、回调客户端和 Kimi / Antigravity 事件定义。修复前 Windows 调试程序对 Claude、Kimi、Grok、Antigravity 的原版 Stop 命令均退出 0 却未投递；修复后原版与 GPUI 参数均各投递一次。临时通道和合成输入另测 Claude Agent / Task 前后配对、Kimi 本机所有者与 SSH 拒收、Antigravity 被动响应、350 KB 载荷、模拟发行版缺失/错配/一致。保持 stdin 打开时测试进程约 0.91 秒退出（含进程启动）。
- 扩展屏隔离 GPUI 窗口用原版 Pi 模板生成夹具，核对原文件路径、取消不写、确认修复、同目录备份和状态回显，修复确认不再显示删除图标。Node.js 22 加载迁移后的扩展（测试路径指向调试程序），模拟每轮重复 agent_start、agent_settled，三轮各一次运行，分别收到完成、失败和中断。不是五种真实 CLI 的完整联调。
- Windows x64：工作区格式、检查、调试构建、严格 Clippy 通过，589 通过、6 忽略；另跑 3 项 Codex 回归均通过。初测发现旧测试用明文改写含空格的 Windows 路径，在新版 Antigravity 启动器中没有改到内容；已改成篡改实际注册参数并断言夹具确有变化。验证原位迁移、旧模板、模块补全与移除、双文件冲突、过期预览、其他应用配置保护。回退按 [README](README.md) 的同目录备份说明操作。
- Apple Silicon 沿用下方 Codex P0 的隔离构建适配做全目标交叉类型检查，通过。Mac 路径移动测试已加入，尚未在 Mac 或真实 WSL 上执行。未打包、推送、触发 Actions 或修改真实 CLI 配置。其他 CLI 的脱敏状态与重试留给 P1。

## Codex Hook P1 · 2026-12-22

- 对照原版 `src-tauri/src/features/hooks/settings/{mod,codex}.rs`、`client.rs`。重复审核表先按当前目录实际注册的标准命令、事件和序号匹配，解析表头并校验整份 TOML，只能单独确认修复全局 `config.toml`，不修供应商 profile。验证单双引号、最后一条为禁用、BOM/CRLF、第三方和格式异常拒写、预览后两份原件变化拒写、同目录备份和再次刷新。回退先退出 CLI 并核对备份；恢复损坏的原件也会恢复重复表。
- 诊断为应用数据目录下 `.codex-hook-status.json`，只存最近回调与上次失败的时间、枚举事件及结果，不保存载荷、会话、通道、命令或原始错误。原子替换，尽力记录，非审计日志；并发、目录不可写或命令未启动时可能没有最新记录。已投递只说明入队。验证临时失败重试、队满、无权限、无效输入、后续成功保留上次失败和无关文件保护。
- Windows x64：格式、工作区检查、调试构建、全目标严格 Clippy 通过，全量 582 通过、6 忽略。初测发现提取审核键后 Claude 旧模板信任状态回归，修正后全量通过。另跑 3 个忽略项通过：新旧协议真实二进制回调（含队满、无标准输出和错误输出）、真实 Codex 0.179.0 托管 profile 安装移除、真实 Codex exec 对隔离 Home 和本机回环响应依次触发 SessionStart、UserPromptSubmit、Stop，核对同一父会话和最终状态。仅测试夹具为当次生成的命令写入模拟审核决定，不使用真实账号或远程模型。
- 扩展屏 GPUI 隔离窗口核对中英文卡片、取消不写、确认修复保留禁用、备份、过期预览拒绝覆盖，以及模拟的最近重试成功与上次队列繁忙展示。未操作真实用户配置。
- 个人仓库的 macOS 工作流新增固定版本 Codex 回环测试；签名后、生成 DMG 前新增暂存二进制和移动副本的回调检查，覆盖空格、中文、单引号、旧入口和失效路径修复。工作流 YAML 解析、打包脚本 bash 语法检查，以及沿用 P0 隔离构建适配的 Apple Silicon 全目标交叉类型检查通过。未推送或触发 Actions，未实际运行 Mac 二进制、安装 npm 包或生成 DMG；仍无用户报错原文，不认定唯一根因。

## Codex Hook P0 · 2026-12-22

- 未拿到用户的 Mac 报错原文。对照原版 `src-tauri/src/features/hooks/settings/{mod,json_hooks,codex}.rs`、`main.rs` 以及 Codex 0.179.0 的 `command_runner.rs`。修复前隔离测试证实原版命令未被识别、5 秒模板未提示修复；未能证明这是该用户唯一的失败原因。
- Windows x64：格式、工作区检查、全目标严格 Clippy、调试构建通过。全量 578 通过、5 忽略；另跑 2 个标记忽略的用例均通过：隔离 Codex 0.179.0 的 profile 安装移除，以及真实调试程序新旧协议的进程回调（合成输入，核对投递、无输出、退出、错配与缺参）。未用真实账号提交任务。
- 扩展屏隔离 GPUI 窗口核对 Stop 迁移：中英文确认、预览后配置变化拒绝写入、重新确认后原件备份、15 秒回调及待审核提示。未操作用户原生配置；回退见 [README](README.md)。
- Apple Silicon：Windows 宿主隔离副本仅为交叉检查切换 GPUI runtime_shaders 并复用本地 Apple 构建脚本适配，应用源码不变，`cargo check --all-targets --target aarch64-apple-darwin` 通过。Mac 专有旧路径、链接及并存安装用例和新旧协议回调已纳入现有测试筛选；未在 Mac 执行，未打 DMG，未验证用户的实际安装环境。

## Hook 通知卡片 · 2026-12-22

- 对照原版 `App.tsx`、`notifications-actions.css`、`terminalStatus.ts` 和 `codex_goal.rs`。Windows 扩展屏隔离 GPUI 窗口、两个临时项目、CMD 终端和合成 Hook；关掉系统通知及任务栏提醒。核对中英文、右下角叠放、关闭图标、长来源省略、外部无跳转、单条关闭和错峰 5 秒过期。点击「去回答」从项目 2 切回项目 1 的原终端，终端会话标识未变；不存在的标签提示已关闭，保留当前焦点。
- 在隔离副本中给测试终端接入托管通道，用 `--subagent-hook codex` 和临时 SQLite 复测：active 不弹，complete 间隔超过两秒重复发送只显示一次，blocked 显示提醒，异步提问显示去回答。单测覆盖限额、失效库、只读查询、去重过期与新一轮重置。首次测试中夹具重复创建临时目录失败，改为幂等创建后全量通过：573 通过，4 忽略；格式、工作区检查、严格 Clippy 和调试构建通过。代码索引排除 `settings/integration/` 子目录，相关调用以源码、差异和实窗复核。
- 未连接真实 CLI 账号、远端服务或验证 macOS 实窗。仅在托管本机 Codex 通道查询已知本地库；无库的旧版按普通 Stop 处理，已有库查询出错或状态未知时不报完成。不复制 CLI 正文作为第三行摘要，不将终端标题送到第三方。无配置或数据库迁移，未打包。

## macOS 文字空白 · 2026-12-22

- 截图中标题、设置与按钮文字同时空白。旧 Apple Silicon 依赖树缺少 `gpui_platform_macos/font-kit`，GPUI 0.3 会选用只排版、不绘制字形的 `NoopTextSystem`。现仅 macOS 启用 `gpui_platform/font-kit`，已核对它传递到 macOS 和 Apple 后端，Windows 未启用。
- Mac CI 的开发程序、制作 DMG 前签名后的程序均执行 `--check-text-rendering`，检查系统字体与 Menlo 对「终」「A」「7」排版后实际选中的字体能产生非空白位图。Windows 上同一检查拒绝空实现，隔离探针使用原生 Segoe UI / Consolas 通过。格式、检查、严格 Clippy、全量测试（569 通过、4 忽略）、脚本语法与工作流 YAML 解析通过。
- 本机未运行 Mac 程序或制作新 DMG。仍需验证 Mac 字形检查和实际窗口显示，特别是标题、设置、中文输入及终端；位图检查不覆盖 Metal 最终合成。

## 子代理分隔线 · 2026-12-22

- Windows 扩展屏隔离 GPUI 窗口，双 CMD 与合成 Codex 转录：派发鼠标事件，验证中英文悬停提示、左右拖动、窄窗上下拖动、方向切换和收起重开。主终端占比分别保留约 65.6% 和 64%，向右拖到边缘限制在 80%。
- 嵌套分屏中将非焦点窗格上下占比拖到约 67%，另一侧仍为 50%；外层普通分屏可独立调宽。锁定时拖动和双击均不改变比例，解锁后双击恢复均分，两个 PTY 会话 ID 与焦点不变。
- 格式、工作区检查、严格 Clippy、开发构建通过；全量测试 568 通过、4 忽略。未测 macOS 实窗或真实子任务派发。

## Codex 终端回滚 · 2026-12-21

- Windows 扩展屏隔离 GPUI 窗口，Codex 0.179.0 续聊合成历史：默认备用屏由 Codex 处理滚轮，终端历史为 0 行。启动时加 `--no-alt-screen` 后有 344 行，拖动滑块至偏移 217，点击回底后偏移归零、按钮隐藏。与 CMD 分屏时，非焦点 Codex 窗格回底（80 → 0）不移动另一窗格。项目直启新会话也进入普通屏。
- 单测覆盖直启、续聊、参数去重、显式屏幕选项和其他 CLI，Windows 替身核对进程实参。格式、检查、严格 Clippy、开发构建通过；全量测试 567 通过、4 忽略。未测 macOS 实窗或真实服务端对话；本次内联模式未启用 Codex 鼠标跟踪。

## 终端鼠标指针 · 2026-12-21

- Windows 扩展屏隔离 GPUI 双 CMD 窗格：定向派发鼠标事件，记录实际交给网格的指针样式和选区。悬停、单击按下及松开为 Arrow；拖选时仅命中窗格为 IBeam，原地松开、移出窗格松开、模拟漏收松开后无键悬停均恢复 Arrow，选中文字仍在。未操作系统鼠标，未测 macOS 实窗。
- 格式、检查、严格 Clippy、开发构建通过。首次全量测试中 `running_pty_keeps_snapshot_readable_until_exit` 退出清理断言失败一次，单测重跑和全量复测均通过（566 通过、4 忽略），原因未确认。

## 文件工作区 · 2026-12-21

1. 面板与文件树：Windows 扩展屏隔离窗口，合成 v11 配置中 696px 恢复为合并 300px，独立文件栏 220px；实测展开单子目录链、右键菜单键盘选取、行内改为中文文件名、根目录新建对话框 Esc 取消、切换项目栏树。测试发现菜单遮挡后仍有路径提示，已限制显示。单测覆盖分模式宽度往返、双向拖动越界后回拉、合并目录操作路径。未覆盖 macOS 真机及中文输入法组字。旧版不识别新增的 panel_widths，回退可能丢失独立面板宽度。
2. 中央文件编辑器：扩展屏隔离项目与 CMD 会话，单击文本、两次 Ctrl+S 并核对落盘、打开第二个文件、切回终端再回编辑器、右键关闭其它文件并取消、收起文件树后继续编辑保存、关闭编辑器回到原终端。点击和按键由测试窗口定向派发，中文文本通过输入处理函数插入。测试覆盖文件组范围、改名后标签、撤销与外部改写、AI 引用格式。未实测系统剪贴板、macOS 或真实用户工作区。

3. GPUI 代码编辑：Windows 扩展屏隔离测试窗口，合成 348 行 Rust 文件。检查中英文、深浅主题、跨行注释、长行软换行、中文中间点选插入与撤销；Ctrl+F 定位到第 345 行，Ctrl+H 全部替换并撤销，单次替换后 Ctrl+S 核对仅目标位置改变。验证整文缩进与取消、Ctrl+滚轮从 13 放大到 15 px、重置、缩略图点击定位。按键及指针事件定向派发，中文直接调用输入处理函数；未覆盖真实 IME 组字、物理拖动或 macOS。轻量词法着色并非完整 Monaco 语言服务；软换行按等宽列估算，点击位置取 GPUI 字形坐标。

4. Markdown、图片、编码、AI 引用：Windows 扩展屏隔离窗口，合成项目覆盖深浅主题和中英文。核对未保存草稿预览、缩放、列表和表格、同文档跳转、跨文档标题跳转及返回、Ctrl+右键源码定位、越界链接拒绝、PNG 只读与二进制提示。快速点击链接曾漏掉首次激活，改用同次点击的按下/释放位置后单击复测通过。测试副本把 AI 上下文写入临时文件而不是系统剪贴板，验证源码全选带 L1-L120，预览和图片只有路径。GBK 和 UTF-16LE 编辑后逐字节核对，GBK 无法编码 emoji 时提示错误并保持原文件。未实测真实剪贴板、系统外链打开、macOS 或所有动画格式。

5. 拖放、剪贴板和批量冲突：Windows 扩展屏 892×586 隔离 GPUI 窗口，定向派发事件。拖到测试 CMD 插入 `@示例项目/a.md `，未发送回车；导入外部文件、树内移动、复制和剪切粘贴均核对落盘。英文界面拖动三个选中项，一项先移动，只提示另外两个冲突，Esc 保留两份源文件；中文界面确认替换后核对目标新内容和隔离回收目录中的旧内容。剪切后最后一次截图未通过遮挡检查，结果按磁盘核对。

   窗口探针替换了系统剪贴板和回收动作，未操作用户剪贴板、回收站或真实终端。Windows 单测在内存中检查 HDROP、Shell 移动标志；另测位图转 PNG、重复目标、目录不合并、未保存保护、确认期间文件变化、回收失败和回收后目标被抢占。未实测资源管理器跨应用粘贴、物理鼠标拖放或 macOS 真机。Windows 宿主缺少 Metal 构建产物，macOS ARM64 仅通过隔离副本启用 GPUI runtime_shaders 的全目标类型检查。跨项目分屏拖放沿用终端聚焦逻辑，可能同步切换文件栏项目。

6. 文件监听、Git 联动和内存管理：对照原版 ProjectFileRefreshController、file_watcher、6b119883、9ed80235。前台按当前本地项目订阅，600 ms 合并事件、限量记录路径，超过 256 个路径按可见范围补刷；启动失败或监听报错时 15 秒轮询。工作树元数据在项目外时用周期 Git 状态扫描补充，不按 .git 文件中的指针扩大文件监听范围。生成目录（如 target、node_modules）与锁文件过滤，不承诺在这些位置实时刷新。只读刷新不丢弃草稿，外部改写后保存仍按原字节校验。Git 状态与 diff、暂存或提交流程分开，已打开的补丁保持原快照。

   Windows 扩展屏隔离项目用本机真实文件事件和临时 Git 仓库核对：外部新建拆开紧凑目录、路径搜索自动出现新结果、外部改写同步到干净标签，输入后出现蓝色星号；再次外部改写后草稿仍在，Ctrl+S 拒写且核对磁盘不变。外部暂存后 U 变 A、切换分支后读到新分支。关闭树仍更新文件，模拟失焦暂停、恢复时补刷新。一次打开 69 个标签，探针读到 12 个文本模型、5 个已释放正文的标签；切回能读到外部新内容，编辑过的草稿仍保留。外部改名后原干净标签关闭并回到最近标签。补测保存后收到事件仍能 Ctrl+Z。测试窗口不抢焦点，探针调用同一订阅入口模拟激活状态，未实测真实前后台切换或 Mac 运行；macOS ARM64 以隔离 GPUI runtime_shaders 副本做全目标类型检查。缓存预算是软限制，不代表整个进程的内存或显存占用。

Windows 本地：格式、check、开发版构建、Clippy 全目标（拒绝警告）通过；537 项通过，4 项忽略。第二轮回归覆盖 Ctrl+Tab 往返、关闭其它标签、连续两次保存和同名改名失败后两文件原内容不变。第三轮单测覆盖 Unicode 字素、跨行高亮、混合换行、BOM、反向跳转、正则捕获组和无效表达式、超长替换拒写与缩略图拖动边界。

文件工作区六轮已接入开发版。SSH 文件树和 Live Server 不在六轮范围内。当前为桌面中央文件视图，不是可任意拆分的终端进程；文件内容不随重启恢复。

### 与递归分屏合并回归 · 2026-12-21

- Windows：`cargo fmt --all -- --check`、锁定依赖的工作区检查、全目标 Clippy（警告视作错误）和开发构建通过。工作区测试 566 通过、4 忽略，含嵌套窗格的文件拖放目标校验。
- 扩展屏隔离 GPUI 窗口：三个 CMD 嵌套分屏，从右侧文件树拖入非焦点窗格，只有命中窗格插入路径，没有执行。点击同一文件进入编辑器，验证 Workspan 开关两种模式的标签切换、Ctrl+Tab / Ctrl+Shift+Tab 循环及焦点；三会话保持运行。未保存时 Ctrl+W 后 Esc 取消，来回切换仍保留草稿，磁盘内容未变。
- 本次未重打安装包，未验证 macOS 实窗、真实 AI CLI 或跨项目实窗拖放。
## 本机默认历史来源自动启用 · 2026-12-21

Windows x64 · `clim-gpui` · 未提交发布。验证入口为启动应用、进入「设置 → 历史会话」以及「打开会话历史」。

- **范围**：当 Codex / Claude 尚未由用户显式保存、停用或清除，且标准本机历史目录存在时，应用在载入工作区和进入历史相关页面时自动采用该目录，首次打开历史页即可读取会话。自动采用不写盘；用户之后的保存、停用或清除才触发原有持久化。手选 CLI Home 继续只用于启动环境，不作为历史目录；其余 10 种只读来源仍需显式启用。
- **兼容**：工作区格式保持 v11。`codex_explicit`、`claude_explicit` 为可选字段，旧工作区缺少该字段时按未决定处理，因此旧版保存的 `{"codex":null,"claude":null}` 会触发一次自动探测；已有停用路径继续保留且不会恢复。旧程序会忽略新增字段，回退不需迁移；需要撤销用户后续保存的来源选择时，使用既有工作区备份流程。
- **自动化**：`cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 与 `git diff --check` 通过。`cargo test --workspace --locked --offline` 通过 513 项，默认忽略 4 项。定向用例覆盖默认目录存在才采用、重复探测幂等、停用/清除后重启不恢复、手选自定义来源不被覆盖。
- **测试环境**：临时测试目录继续使用仓库内 `.tmp-test` 隔离系统 `TEMP`，测试后清理。
- **实窗验收**：使用独立构建目录和隔离 `FARDOCK_HOME`、合成 Codex / Claude JSONL 与会话来源为空的旧工作区，在副屏 120 DPI 核对。首次进入历史来源页显示「已启用 2」，Claude Code / Codex CLI 的自动采用路径均在；打开历史页直接列出两份合成会话。随后在界面停用 Claude、清除 Codex，退出并以同一工作区重启，来源页保持「已启用 0」，历史页保持未启用状态，没有被再次自动探测。截图仅保留在本机 `.codex/ui-review/`，未入库。
- **未覆盖**：没有用真实用户目录或账号做写入性验收，没有逐一测试 10 个额外来源或 macOS；真实窗口未重复验证手动检测、保存和目录选择器等既有交互。

## 旧版 CLI-Manager 工作区导入 · 2026-12-21

Windows x64 · `clim-gpui` · 未提交发布。验证入口为「设置 → 同步与备份 → 从旧版 CLI-Manager 导入」，使用合成 SQLite 数据库和临时项目目录，不读取真实用户数据。

- **范围**：默认目录按旧版安装版规则解析为 `USERPROFILE`（其次 `HOME`，再回退系统主目录）下的 `.cli-manager`，卡片显示该路径并可直接读取预览，便携版或自定义目录仍通过系统选择器另选。只查询旧库的 `groups`、`projects`、`command_templates`，不读取历史对话或其他表。导入项目、目录层级、命令模板、已识别 CLI/Shell、通过校验的参数与本地启动命令，以及非敏感且非保留的环境变量。SSH、失效或链接路径、未知解释器、带内嵌参数的命令、敏感项、供应商绑定、代理、计费日志、Worktree 和外部 CLI 配置均跳过，并在预览计数。
- **失败与取消**：缺失或损坏数据库、依赖链接/网络路径、超过大小或行数上限时拒绝导入。离开设置页或重选目录会使旧异步结果失效。确认后经现有串行写入器提交，写入成功前不改内存工作区；写前把当前有效 `workspace.json` 另存为 `workspace.before-import-*.json`，再原子保存。当前工作区损坏或写入失败时保留原文件。
- **自动化**：`cargo fmt --all -- --check`、`cargo check --workspace --locked --offline`、`cargo clippy --workspace --all-targets --locked --offline` 通过。`cargo test --workspace --locked --offline` 通过 512 项，默认忽略 4 项。定向用例覆盖完整导入与重复导入幂等、继承目录路径、旧库缺列与 `group_name` 合成目录、CLI 别名与不安全启动配置过滤、分组循环、缺失/损坏数据库、读取前后旧库字节不变、导入前备份与损坏工作区拒写、界面异步状态失效，以及旧版默认目录映射。
- **测试环境说明**：系统 `TEMP` 在 Windows 下创建临时目录报拒绝访问，测试期间改用仓库内 `.tmp-test`，并放置仅用于阻止 Git 识别父仓库的无效 `.git` 标记；测试后删除临时目录，未修改产品代码。
- **未覆盖**：没有用真实 CLI-Manager 数据目录做端到端导入，也没有完成 GPUI 实窗逐项点击验收；界面只验证了状态机和编译，真实窗口仍需验证目录选择、滚动布局、中英文显示、键盘焦点与写回提示。
- **兼容与回退**：工作区保持 v11，旧库只读，不改变 CLI-Manager 数据。需要撤销一次成功导入时，退出应用，核对同目录最新的 `workspace.before-import-*.json` 并将其复制回 `workspace.json`；该备份也是普通工作区文件，可用现有恢复流程检查。

## 工作台与分屏回归

2026-12-21 · Windows x64 · TEMP。只读观察 1.5.4 安装版窗口。GPUI 用独立构建目录、`FARDOCK_HOME`、临时项目和合成记录。按进程路径、PID 和窗口句柄定位客户区。实窗包含本地已有的样式改动，独立提交版本另做编译和测试。场景逐项见[界面迁移与验收](docs/GPUI界面迁移与验收.md#workspan-与多窗格实窗对照)。截图仅在本机保留。

### 自动化与构建

| 环境 | 执行与结果 |
|---|---|
| 只含本轮代码的独立副本 | 基于 `876dd28f` 核对 44 个源码文件。`cargo test --workspace --locked --offline` 通过 504 项，默认跳过 4 项。另用 `--include-ignored` 独立重编，508 项全部通过。`cargo clippy --workspace --all-targets --locked --offline` 无警告 |
| 含本地已有编辑的工作树 | `cargo +stable fmt --all -- --check`、`cargo check --workspace --locked --offline`、隔离调试构建通过。全量测试 511 项通过，4 项默认跳过，再执行 `--ignored --test-threads=1` 通过 4 项。Clippy 结束码 0，已有未跟踪文件 `src/settings/sidebar/live.rs:672` 有一条 `manual_checked_ops` 警告 |
| 本机 Codex 0.179.0 | 四项附加用例均使用临时 CLI Home 和测试配置，验证 ConPTY 中合成图片、带空格的中文路径及多图识别、长 profile、Hook 变更后复审、子代理 Hook 安装与移除。未向模型提交消息 |

固定工具链未提供 rustfmt，格式检查使用本机 stable。构建期间有 `rustc-retry` 报告的 `0xC0000005` 和 `R6016`，最终检查与测试命令退出码均为 0。多个副本复用依赖缓存时，首次切回工作树复用了独立副本的测试程序，已触发重编并核对测试数、独有用例和编译路径。

### 操作与异常

- **T01、T05、T06、T08**。四个本地 CMD 纯鼠标拖动从单窗到四窗、合并再拆分。各窗回显不同输入，位置调整不清空原终端。实窗检查跨项目右键分屏、Esc、关闭确认取消、窗格最大化和还原。单测覆盖六窗、几何邻接、同窗排序、无效目标与会话去重。分隔条宽 4 逻辑像素，比例 20%–80%，双击还原 50%。
- **T02、T03、T04**。200% 下 14 号 Cascadia Code 的行距为 30 物理像素。折叠项目栏悬停显示目录，已修正拖动终端标签时项目树误显示根目录落点。统计用合成 13 个样本、41.8K 用量。仅分配面板大小的绘图区域时截取失败，改用当前客户区取图、校验标记和裁剪，得到 660 × 1303 物理像素的可见面板。验证副本将剪贴板写入替换为输出像素，未改系统剪贴板。
- **T07、T11**。实测工作区拆出、整体嵌套、改名、底部停靠和切回传统模式。锁定与标记设置重启后保留，目录三个项目进入同一新窗格的三个标签。重启时活动标签曾被遮挡，修复后已在窄窗复核。取消分屏按偏好合并或关闭，命令面板和菜单共用实际动作文案，最后一轮文案调整通过中英文单测，未补实窗。
- **T09**。两个父会话各两个任务，由 Codex 替身在真实 ConPTY 中运行，通过 `--subagent-hook codex` 发送事件，另行写入合成 JSONL。仅收到启动信号未分屏，完整消息后分别打开，切换焦点仍更新。输入仍进入主终端，已读内容与延迟收起互不影响。隐藏页只为待发现任务保留有限发现时间，单测覆盖过期和迟到结果。
- **T10**。两个工作区共五个会话。退出后确认重开，核对四窗独立比例和右下焦点。单独改变一个项目的启动上下文，恢复时跳过该项。另一次移走一个临时目录触发启动失败，仅移除对应节点，随后还原测试目录。单测覆盖 v1 跨项目双窗迁移、重复引用、版本不匹配、畸形和超限数据、加密及一次性消费。
- **T12 剩余范围**。100% 环境下 PrintWindow 多次返回黑帧，不能据此判断界面显示。未覆盖 125% / 150%、跨屏、完整快捷键与中文 IME、四窗内系统剪贴板和附件路由、全屏 TUI、在线 Codex / Claude 并发派发、WSL、SSH 和 macOS。完整时间轴回放、高级 Git 及远程历史不在本轮范围。

### 兼容和回退

工作区格式仍是 v11，旧配置缺省使用 Workspan，取消分屏默认合并。正常退出时按偏好写入加密 v2 快照。Windows 使用 DPAPI。可读旧 v1 快照，先消费快照，再按有效启动上下文创建新会话并映射 ID。不会恢复原进程、屏幕文字或临时转录，不提供崩溃恢复。

回退前先保存终端中的工作，退出应用并备份工作区和快照。旧版无法读取 v2。需要重开时，先用新版消费快照并完成工作，再关闭「设置 → 通用 → 恢复上次终端会话」并正常退出。也可在应用退出后另存并移开快照，再运行旧版。保留当前配置备份以便切回新版。

## Windows 旧版 Hook 修复 · 2026-12-18

- 同目录升级后，六种 CLI 的标准旧回调可确认修复或移除。测试覆盖部分升级、重新检查、第三方命令位置、修改过的模板和跨目录冲突。Pi 的事件共用扩展程序路径。没有改写信任、状态栏或安装器逻辑。
- Windows 扩展屏隔离 GPUI 窗口使用合成配置，调用设置页的修复与确认处理流程：确认前原文件不变，确认后备份与旧文件一致，9 条 Codex 命令更新，其他回调和全局开关保留，六项已安装、信任待审核。未代用户审核或验证真实 CLI 事件投递。
- fmt、check、Clippy 全目标通过。临时窗口测试与项目共用 Cargo 缓存导致一次误跑临时测试；用项目源码重编并核对测试列表后 475 通过、4 忽略。隔离 NSIS 安装、升级、卸载与数据保留测试通过。Release 安装包 CRC 与便携包内容校验通过，未覆盖在用安装。
- 回退前退出相关 CLI，核对并恢复此次变更前的同目录备份，避免覆盖后续编辑；旧命令需对应旧版程序。工作区格式不变。

## 跨平台适配

2026-12-18 第六轮，以 `a7a9eb9` 为本轮基线。「完成」需在目标系统验证可用；写入工作流、解析依赖或 Windows 通过不等于 Mac 通过。「未开始」仅指本次 Mac 适配，不代表 Windows 缺少该能力。

| # | 范围 | 难度 | macOS 状态与验收缺口 |
|---|---|---|---|
| 1 | GPUI 渲染 | 低 | 进行中：第三、四轮 macos-15 已通过 Apple Silicon/Metal 工具链检查及原生构建链接，仍待首帧和缩放实测 |
| 2 | 终端模拟器 | 中 | 已接入：共用终端网格及事件循环，Unix PTY 独立 argv；新增真实 Sh 中文目录、尺寸、代理与退出码测试，待 Mac 执行 |
| 3 | Shell 管理 | 高 | 已接入：Zsh、Bash、Fish、Sh、Pwsh 和自定义程序；无项目扫描不再把 Finder 的当前目录当项目。待实测登录环境与自定义程序 |
| 4 | CLI 启动 | 高 | 已接入：PATH、Homebrew、用户工具目录和 NVM 默认版本解析；按 Unix 引号拆成独立参数，不执行参数里的脚本。待逐个验证 CLI 安装、启动及续聊 |
| 5 | 供应商管理 | 高 | 已接入：Keychain 密文、模型列表、配置差异、Codex 专属 profile 和 Claude 临时设置。待 Mac 验证钥匙串、真实 CLI 读取和服务端请求 |
| 6 | 代理管理 | 中 | 已接入：本地环境大小写同步、项目覆盖、认证密文；待 Mac 隔离钥匙串重载与实际代理流量验证 |
| 7 | 网络请求 | 高 | 已接入：价格同步、GitHub 公开资源下载、模型发现与历史智能标题。待 Mac 验证系统 curl、证书与公共下载代理。Skills 安装、Hook 投递分别归第 12、13 项 |
| 8 | 文件系统 | 高 | 已接入：文件树、创建、编辑、改名、复制、移动、废纸篓及快捷键。待原生验证 APFS、访达定位与废纸篓行为 |
| 9 | Git | 低 | 代码已接入，待 Mac 验证：PATH 优先，补查两种 Homebrew 路径和系统目录；非可执行文件、相对路径、项目内程序与指回项目的链接不作为 Git 来源。复用状态、差异、暂存、提交和历史测试 |
| 10 | 历史会话 | 高 | 已接入：来源探测、只读索引与检索、OpenCode SQLite、智能标题、Claude/Codex 预览及续聊校验。待实测钥匙串缓存重启与真实 CLI 续聊 |
| 11 | 会话恢复 | 高 | 已接入：通用设置、正常退出加密快照、一次性重开、同卷历史归档和还原。待 Mac 实测钥匙串、重启、分屏、文件冲突及跨卷拒绝 |
| 12 | MCP、Skills | 高 | 已接入：本地清单、项目投放、Claude / Codex 原生 MCP 预览与写回、本地和 GitHub Skills 安装。待 Mac 验证 APFS 目录替换、GitHub 下载与 CLI 实际加载 |
| 13 | Hook、子代理 | 高 | 已接入：本机注册和移除、托管与外部事件、子代理关联、通知目标、Dock 和 WAV。待 Mac 验证实际 CLI、回调、系统通知及音频 |
| 14 | SSH | 中 | 已接入：系统 /usr/bin/ssh、独立参数、本机与远程代理隔离；未连接真实主机，未验交互认证和重连 |
| 15 | 资源监控 | 中 | 已接入：CPU、内存、网络、磁盘、主机信息和进程排行。Mac 不提供 GPU、独立显存或工作集修剪；待核对原生 APFS、驻留内存、网卡变化与界面 |
| 16 | 快捷键、剪贴板 | 中 | 已接入：Command 映射、Ctrl 中断、Option 拖选、Unix 路径转义与 TIFF 转码；待 Mac 原生剪贴板、输入法与分屏实测 |
| 17 | 窗口、主题、字体 | 中 | 已接入：透明标题栏、系统窗口按钮、拖动与双击、布局入口、关闭检查；共用主题观察、系统字体与 Menlo。已补字体后端及字形自检，待 Mac 验证文字显示、窗口控件、明暗切换与中英文字宽 |
| 18 | 数据目录及打包 | 中 | 已接入：[独立数据目录](README.md#本地数据与卸载)、[Apple Silicon 预览包](scripts/package-macos.sh)及手动 CI；未实际生成 .app 或 DMG，无 Developer ID 签名或公证 |

**第六轮范围**：第 15 项基础资源监控。累计 17 项代码接入待验、1 项进行中（GPUI 渲染）。参照 CLI-Manager 1.5.4 的 `features/system/{resources,app_memory}.rs` 及前端轮询规则。共用 sysinfo 0.39.5，仅启用 system、network、disk。工作台信息栏、资源卡片、CPU 猫和开发者诊断共用一个后台采集器，窗口不可见或无需求时停止采集。按显示项合并请求，普通轮询约 2 秒、仅面板约 2.5 秒；差值项先预热，主进程内存至少间隔 5 秒，磁盘、进程、系统信息和 Windows GPU 常规刷新至少间隔 8 秒。

**第六轮验证**：Windows 格式、锁定依赖检查、开发构建、全目标严格 Clippy 通过，全量 473 通过、4 忽略。8.3 短路径 TEMP 下按工作流筛选 259 通过、1 忽略。首次筛选暴露启动采集耗时会使应用内存缓存提前跨过测试预期的 5 秒边界，已改用显式时钟分别验证复用和过期，保留真实系统采样。定向用例在本机获得网络、磁盘和 GPU 读数，并覆盖差值预热、设备增减、计数器回退、缓存、关闭及重开。Apple Silicon 隔离副本全目标 Rust 类型检查通过。未触发 Actions，未验证本轮 Mac 原生链接、读数和窗口。

**Windows 窗口验证**：在独立工作区和临时源码副本中，扩展屏无焦点打开 GPUI 实窗，调用资源面板的实际切换方法。读到 CPU、内存、应用内存、系统盘、四项速率、整机和当前进程 GPU、五条进程及两次趋势采样。调用测试实例自己的工作集修剪入口后读到内存值，未测量释放量。切走并关闭信息栏后需求为空，重开时先预热再恢复读数；前台窗口未变。不代表人工逐项点击或 Mac 验收。

**兼容与回退**：工作区仍为 v11；不新增持久采样数据，未修改用户配置。进程列表由工作集排序改为 CPU 优先，内存作次级排序；仅显示名称和数值，不采集命令行用于展示。回退至 `a7a9eb9` 时一并还原 Cargo 清单及锁文件并重新构建，无需迁移数据。

**第五轮范围**：第 11、12、13 项。18 项中 16 项代码已接入待验，1 项进行中（渲染），1 项未开始（资源监控）。这里统计的是接入范围，不是产品可用率。

**第五轮本地验证**：Windows 格式、锁定依赖检查、开发构建、全目标 Clippy（`-D warnings`）通过；全量 471 通过、4 忽略。用 8.3 短路径 TEMP 运行工作流同一组筛选，248 通过、1 忽略。隔离副本使用 Windows curl.exe 验证 Mac 传输逻辑，13 项通过，含第三方目标摘要及多行文本回环，没有向真实目标发消息。Apple Silicon 隔离副本全目标 Rust 类型检查通过，仍有 3 个未接入的资源监控变量警告。新增独立钥匙串快照、通知目标和原生 Hook 二进制回调测试步骤；本轮没有运行远端 CI，没有验证 Mac 链接、系统权限或实机界面。

**数据与回退**：工作区仍为 v11。正常退出只保存核对重开所需的状态，不保存终端正文。Mac 归档先写清单再同卷移动，冲突不覆盖；文件锁是协作锁，操作前应关闭外部同类 CLI。原生配置需用户确认，已有文件先备份，不代替 CLI 信任审核。外部 Hook 接收默认关闭；系统通知需 .app 和系统许可。回退至 `2ccafc9` 前先在本版还原所需历史、移除本版安装的 Hook，关闭恢复并退出，再保留工作区、钥匙串、项目文件及 CLI 配置备份；代码回退不会撤销投放或恢复原件。

**第四轮范围**：第 7、8、10 项。累计 13 项代码接入待验、1 项进行中、4 项未开始。未验收 Mac 桌面。

**第四轮验证**：Windows 工作区格式、锁定依赖检查、开发构建、全目标 Clippy（`-D warnings`）通过；全量 470 通过、4 忽略，按扩充后的工作流筛选 151 通过。Apple Silicon 隔离副本全目标类型检查通过，仍有未适配的集成和扩展警告。上述本地检查不含 Metal 链接、APFS、废纸篓、系统钥匙串或原生 UI。

**第四轮个人仓库诊断**：[e4e8c89 · 运行 50222086732](https://github.com/GAMPA228/FarDock/actions/runs/50222086732) 两平台均已构建链接，定向测试失败：macOS 1 项、Windows 7 项，未进入 Mac 独立钥匙串步骤。共用失败项是 Git 工作树路径按字面比较；其余 6 项涉及受保护的供应商配置和 Skills。Windows 本机用短目录别名作为 TMP/TEMP 复现完全相同的 7 项失败；用含 `..` 的别名另行复现 Git 返回规范路径。Mac 临时目录系统别名是推断，未读取远端路径。

**诊断后本地修正**：只对 Windows 测试子进程展开临时目录别名，工作树测试对比实际存在的绝对目录，不改产品的短路径和链接拦截。相同短路径环境下用工作流脚本重跑 151 项全通过，格式与严格 Clippy 通过；未再次推送或远端运行。临时 Rust 断言失败样本已验证诊断脚本保留非零退出码并生成源码位置注释。

**网络与数据**：在 Windows 隔离副本用系统 curl.exe 和必需的 SystemRoot 运行 Mac 传输代码。取消时可能以连接重置而非 EOF 结束，修正回环断言后 7 项通过：覆盖认证、含中文引号和换行的标题 POST、重定向拒绝、响应上限及中途取消。未请求公网供应商、GitHub 或价格源。公开下载只允许白名单 HTTPS，可继承 HTTPS/ALL/NO_PROXY 环境；私有请求不走代理，密钥与正文通过管道传递。文件操作和历史测试限临时样本，不触碰真实数据。工作区仍为 v11，回退到 `4aeeffd` 时退出试验实例并保留独立工作区、CLI Home 和钥匙串，代码回退不撤销项目文件操作。

### 第三轮记录（第 3、4、5 项）

**远端结果**：[个人仓库 c37814c](https://github.com/GAMPA228/FarDock/actions/runs/50216899744) 与本地 `4aeeffd` 代码树相同。Windows 和 macOS 均通过原生可执行文件构建与链接，随后在定向测试步骤失败（Windows 退出码 1、macOS 101）。一次性钥匙串步骤未执行。公开注释未包含失败用例，未据此推断根因；本轮结果不能代替第四轮验证。

**Windows 验证**：格式、锁定依赖检查、开发构建、全目标 Clippy（`-D warnings`）通过。全量 468 通过、4 忽略；工作流同范围 54 通过。隔离源码副本在左侧扩展屏以不激活方式启动，通过项目启动入口运行测试用 Codex 替身，终端回显与替身文件均验证 `--profile qa-profile --tag "Demo Space"`，退出码 0，前台窗口未改变。未使用真实 CLI、账号或公网供应商。

**跨平台验证**：沿用下述隔离方式，Apple Silicon 全目标 Rust 类型检查通过。另在 Windows 隔离副本调用本轮 Unix 参数解析和模型发现逻辑，替换为系统 curl.exe；首次清空子进程环境时 Windows 缺少 SystemRoot，无法连接回环。仅测试副本补回该变量后 8 项通过，覆盖引号、敏感参数、认证头、活动密钥、重定向和响应上限。此验证不覆盖 macOS 的系统 curl、文件权限或钥匙串。Mac 工作流增加一次性钥匙串、配置冲突、链接拒绝、双 CLI 替身 PTY 启动与清理测试；该轮远端结果另行核对。

**兼容与回退**：保持工作区 v11，不把一个系统的解释器或密文自动替换成另一端的配置。Windows 仍使用原参数规则和 WinHTTP；第三轮 macOS 仅供应商模型发现使用系统 curl，密钥通过标准输入传递。Codex 只更新自有 profile，Claude 使用临时文件。回退至上一轮 `066f0bc` 前退出试验实例，保留独立工作区、CLI Home 和钥匙串；旧版不支持本轮新增的原生配置路径。

**交叉检查与限制**：直接检查 `aarch64-apple-darwin` 时，Windows 宿主无法生成 GPUI 的 `shaders.metallib`。仅在本机隔离副本切换 GPUI 的 `runtime_shaders`，让 Apple 构建脚本在宿主拼接真实着色器源码，未改仓库依赖配置或 Cargo 注册表。以同一份应用源码执行 `cargo check --all-targets`，Rust 类型检查通过；仍有集成、扩展等未适配模块的未使用代码警告。未链接、编译 Metal 或运行 Mac 程序。预览脚本通过 Git Bash 语法检查；用模拟 Mach-O 头和真实 Windows 可执行文件分别生成锁定平台许可清单（391 / 373 个依赖），不代表签名、挂载或安装成功。

**后续与回退**：在 Apple Silicon 运行[原生工作流](.github/workflows/gpui-platforms.yml)，含临时钥匙串、代理及供应商保存重载、Unix PTY 测试，手动选择预览包时才构建 DMG。随后实测窗口、输入、代理和 SSH。Windows 保持工作区 v11 与 DPAPI；Mac 使用独立目录和本机钥匙串，不复用 Windows 配置或密文。回退至上轮代码时使用试验前的工作区副本，不要删除钥匙串条目或原数据。

## 远端合并回归 · 2026-12-17

本地 `57a9e5a8` 与 `origin/clim-gpui@5598de1f` 合并。Windows x64，格式检查、工作区 `cargo check --locked`、全目标 Clippy（`-D warnings`）、`cargo build --locked --bin cli-manager` 通过，文件版本 1.5.4。沿用下方的仓库内临时目录与 Git 单项过滤，461 通过、4 忽略、1 过滤。新增合成 v9/v10 代理标识、停用端点、加密凭据与地址绑定检查，未操作真实配置。合并后工作区 v11 的回退见 [README](README.md#本地数据与卸载)。

`python -X utf8 scripts/test-installer.py` 的隔离 NSIS 编译成功，写出测试载荷和卸载器后，在 QA 注册表写入阶段退出 2，未读到安装记录。独立提取 `5598de1f` 原版脚本与安装源码，同一测试也在首次预期成功的安装处返回 2。未确认系统层原因，不能判定安装、覆盖或卸载通过。未打正式包、未操作现有安装；合并后的实窗、真实代理和第三方通知未验。

## S6 全局回归 · 2026-12-17 · 部分验证

Windows x64。桌面锁定，Mica 仅识别 2560×1440、100% 的一块屏幕，未截取桌面或操作安装版。实窗验收仍开放，S5 的 125% 结果只代表当时的构建。本轮在独立源码快照上同步 S6 修改，用 GPUI `test-support` 隐藏窗口驱动视图、事件处理和本机 CMD；隔离工作区、CLI 配置和临时目录。探针与图片仅留本机，不进入应用构建。下列检查不等同于正式版配对或真实鼠标键盘操作。

| 场景 | 实测与边界 |
|---|---|
| W01 空树 | 1200×800，中文、精致图标、Code 晴昼。标题栏和列表 5×5 中位色均为 `#FFFFFF`，项目顶栏 `#F3F5F8`。间隔约 800 ms 的两帧中 Hook 灯周围 31×31 区域有 249 像素变化，仅证实动效在变化。新建空路径提示错误，Esc 取消。 |
| W02 多标签 | 两个项目、四个 CMD、文件面板、溢出切换。模拟悬停长项目名，显示操作和路径提示。独立终端内部 `#282C34`。展开项目栏复测见下。 |
| W03 跟随 | 切跟随后终端内部为 `#F5F7FA`，输出 80 行、滚动，再恢复独立主题。未覆盖完整 ANSI 与选区。 |
| W04 分屏 | 深色英文，两个窗格分别输出专属标记，断言两边不串；关闭确认按 Esc 后保留四个标签。未实拖分隔条、切换系统全屏。 |
| W05 窄窗 | 820×540、英文、18 px、经典图标、项目栏靠右及面板靠左，28 个项目切至末项后列表跟随。未覆盖真实供应商标记和拖放。 |
| B01 面板 | 文件树、Git 两个未跟踪文件、供应商空态、统计、无来源历史页隐藏右工具栏；原位模板输入后回车未执行。样例仓库复查仍为两项未跟踪。未验真实服务、续聊、写入及资源采样准确性。 |
| P01 设置与表单 | 依次渲染 17 个设置入口，不代表逐项业务通过。设置页 Ctrl+Shift+T、Ctrl+O 未新开标签或进入项目选择。新建表单注入中文预编辑，按 Enter、输入测试串、Tab、F4、两次 Esc，回到工作台后四个 CMD 均无测试串。未验证物理输入法候选窗。 |

**全屏宽度回归**：修复前以全屏 908 逻辑像素代入绘制和操作路径，项目栏分别为 174 和 64，展开误写 `panel_hidden=true`。修复后 `dock::fullscreen_reclaims_both_margins_before_hiding_a_panel` 覆盖 901–914 的全屏与普通窗口边界；另在普通窗口宽 920（可用 908）实际调用展开逻辑，项目栏 174、文件面板 272、终端 420，`panel_hidden=false`。此项不是物理全屏测试。

**缩放与性能**：固定 1200×800 逻辑视口，模拟 125% → 150% → 100%，标题栏绘制矩形分别为 1500×32、1800×39、1200×26 缩放像素；未模拟 Windows 跨屏消息或系统贴靠。下表为调试构建，每项预热 5 次后取 30 次 `draw` 与清理耗时，单位 ms，中位样本 / P95。

| 动作 | 修复前 | 修复后 | 修复后复跑 |
|---|---:|---:|---:|
| 标签切换 | 6.22 / 8.12 | 7.71 / 8.19 | 4.88 / 6.32 |
| 终端滚动 | 6.19 / 7.57 | 6.72 / 7.30 | 4.51 / 6.28 |
| 分屏重绘 | 6.31 / 7.13 | 7.16 / 7.61 | 4.95 / 6.19 |

探针进程每约 90 ms 采样，三轮工作集峰值约 135 / 138 / 140 MiB。包含测试与取图开销，非稳定驻留值。绘制计时不含输入处理、屏幕呈现或 PNG 编码，轮间负载不同，不据此断言帧率或性能提升。

**工作树验证**：`cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo build --locked --bin cli-manager`、`git diff --check` 通过。`TEMP`、`TMP` 指向仓库内临时目录，`cargo test --workspace --locked -- --skip git::reader::tests::rejects_outside_paths_non_repository_and_external_filters` 为 418 通过、2 忽略、1 过滤。单跑过滤项失败：仓库内目录被识别为父仓库子目录；改用系统临时目录在创建时遭 Windows 错误 5。未修改测试或放宽 Git 隔离。需在可写、非仓库临时目录重跑。[待验项与回退](docs/GPUI界面迁移与验收.md)。

## 三级代理与项目设置

2026-12-17 / Windows x64，参照 `master@ef10c4a7` 的 `ProxySettingsPage`、`ProxyEndpointFields`、`ProxyCopyFromMenu`、`ProjectProxySection`、`proxySettings.ts`、`terminalLaunch.ts`、`settings.css` 及 `system/proxy.rs`。仅使用隔离工作区、合成凭据与本机回环，不读取正式版配置。

- Mica 定向截取副屏 120 DPI 的 GPUI 测试窗口。中文浅色验证全局折叠、空地址拦截、填写认证与绕过列表、端口可达和拒绝、启用并保存、复制含认证的全局规则、更改 SOCKS5H、Agent 直连、项目跟随摘要与自定义空地址拒绝。宽窗双栏、窄窗上下布局。未将遮挡或空白截图计入验收。
- GPUI 测试构建离屏绘制英文深色页面。重读前述全局、Claude 和 Codex 配置；在编辑项目时输入含认证的 SOCKS5H URL，走项目提交和工作区重读，再次展开后核对协议、主机、端口、用户名、密码遮罩和排除项。工作区代理 URL 无凭据，认证单独加密。没有与安装版逐像素配准。
- 真实 ConPTY：三个并存 CMD 用批处理分别回读项目覆盖、启动命令命中 Agent 直连、旧项目强制全局；显式 HTTPS 变量均保留。另有 Codex 替身读回全局、回环排除及状态行参数。临时回环 SSH 服务与系统 OpenSSH 通过标题握手核对项目变量输入及参数脱敏；不等于实际远端登录脚本会保留这些变量。未测试第三方服务转发、真实账号、各工具对环境变量的支持、WSL 发行版和中文 IME 候选窗。
- `cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`git diff --check` 通过。占用中的默认 EXE 未覆盖，使用 `cargo rustc --locked --bin cli-manager` 独立链接开发版。代理定向 11 项通过；工作区回归 418 通过、2 默认忽略、1 过滤。过滤的 `git::reader::tests::rejects_outside_paths_non_repository_and_external_filters` 在仓库内临时目录被 Git 识别为子目录，在仓库外创建临时目录遇到 Windows 错误 5，未修改该测试。
- 兼容已有 `Custom`、`Global`、`System`、`Follow` 和 `Direct` 数据。旧开发版不能解析新工具、停用的全局端点、项目自定义端点或代理认证字段；回退时还原修改前的工作区副本。导出备份会剥离代理认证，不能用于恢复该认证。

## S5 设置与浮层 · P01 · 2026-12-17

Windows x64，扩展屏 120 DPI。使用当前工作树的独立调试构建，隔离 `FARDOCK_HOME`、CLI 配置和临时目录，只运行本机 CMD。以 `master@ef10c4a7` 源码为参考，未修改正式版或真实工作区。Mica 单窗证据保存在本机 `.codex/ui-review/`，不纳入版本库。遮挡时停止截图，不使用被遮挡画面作证。

| 检查 | 实测结果与截图文件 |
|---|---|
| 设置导航、通用 | 1484×824 浅色：五组导航可滚动，通用页三列配色。语言下拉展开后 Esc 回到通用，前后 PNG 哈希相同。深色切换、重启保留，再切回 Code 晴昼。`s5-general`、`s5-language`、`s5-close-lang`、`s5-review` |
| 终端 | 折叠终端行为，重启后仍折叠。1026×676 深色可见三个组与 One Dark 预览，回到大窗重新展开。首测发现导航提示挡住下一项、滚动条贴卡片，已去掉重复提示、调整滚动条位置后复测。`s5-terminal`、`s5-compact`、`s5-expanded` |
| 表单、菜单 | 右键项目 → Esc；新建项目空路径保存，路径聚焦红框，错误说明与操作按钮可见。名称输入中文，Tab 到路径，F4 打开 Shell 并向上展开，Esc 先关下拉再取消表单。返回 CMD 提示符未出现输入内容。`s5-menu`、`s5-new`、`s5-error`、`s5-tab`、`s5-shell`、`s5-return`、`s5-cancel` |
| 保存、重启、确认 | 另建本地 `second` 项目，核对 v9 文件有两项且选中第二项。退出确认先 Esc 取消，再确认退出；重启显示两个项目和恢复提示，确认后两个 CMD 标签恢复，当前目录为 `second`。再次打开退出框并取消。`s5-saved`、`s5-restore`、`s5-quit`、`s5-stay` |

`cargo check --workspace --locked`、`cargo build --locked --bin cli-manager`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`git diff --check` 通过。仓库内临时目录下运行 `cargo test --workspace --locked -- --skip git::reader::tests::rejects_outside_paths_non_repository_and_external_filters`：413 通过、2 忽略、1 过滤。过滤项要求仓库外目录，单独使用系统临时目录运行时在创建目录时报 Windows 错误 5，未通过。`cargo fmt --all -- --check` 仍列出并行代理改动；S5 单独修改的文件格式检查通过，共用的设置与表单文件仅剩代理相关格式差异。

**未覆盖**：中文使用定向字符消息，不代表真实 IME 候选、组合或取消；未实测所有自定义组合键和独立提示条。其余设置页只核对入口与分派，不代表完成业务回归。未做正式版同屏配对、跨 DPI 或像素评分。[P01 清单、差异与回退](docs/GPUI界面迁移与验收.md)。

## S4 补图复测 · 2026-12-17

Windows x64、120 DPI、Mica 隔离单窗。只用独立 v9 工作区、合成主会话和本地 CMD。以下结果取代早期「＋新建」建目录、右栏模板进设置及统计仅文本的结论。

| 用户图号 | 实测与限制 |
|---|---|
| 1 | 左上「＋新建」显示「新建项目」表单，文件夹加号显示树内输入框。历史页无最右工具栏，关闭返回工作台。未保存新项目。 |
| 2 | 合成四条对话核对筛选、会话卡、标题、ID 和操作行顺序、搜索、标签与气泡。未做原版跨 CLI 转换、编辑记录或真实续聊。 |
| 3 | CMD 通过统计卡手动关联同目录合成 Codex JSONL。用户 2、助手 2、工具 1；输入 3K、输出 920、缓存读取 7K、写入 0，合计 10.9K，4 点趋势、峰值 5.2K，2700/16000 显示 16.9%，费用来自本地价格。未接入真实 CLI 或核对账单。 |
| 4 | 实机核对系统信息、CPU 变化、物理内存环图、上下行曲线、系统盘容量和读写速率。未测多网卡切换、逐线程明细和长时采样。 |
| 5 | 右上原位弹出；当前项目看不到另一项目模板，全局筛选仅显示全局项。输入 `Example` 并按 Enter 不穿透，Esc 后重开，点 ▶ 仅向隔离 CMD 提交一次 `echo workspace` 并见输出。未实测 SSH、备用屏、会话重开竞态、中文 IME 或删除写入。 |

`cargo fmt --all -- --check`、`cargo build --locked --bin cli-manager`、`cargo check --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings` 通过。仓库内临时目录运行测试 407 通过、2 忽略、1 过滤。单跑 `git::reader::tests::rejects_outside_paths_non_repository_and_external_filters` 未通过：仓库内临时目录被识别为子目录，系统临时目录创建失败（Windows 错误 5）。不改该用例。无持久化格式变更；回退本轮代码并重建即可，已执行的 Shell 命令不随回退撤销。

## S4 首轮记录（补图前）

[业务面板验收步骤](docs/GPUI界面迁移与验收.md) · Windows x64，独立 `FARDOCK_HOME`、合成 v9 项目、临时 Git 仓库、本机合成 Codex JSONL 与无密钥的配置引用。用 Mica 在扩展屏核对开发版路径、PID、句柄与遮挡后取单窗，120 DPI。参照 `master@ef10c4a7` 的 `FileExplorerSidebar`、`GitChangesTree`、`HistoryWorkspace`、`ProviderQuickSwitchPanel`、`SystemResourcesPanel`、`CommandTemplatePanel` 及相应样式。下表为 GPUI 前后对照，不是安装版全窗评分。

| B01 场景 | 操作与结果 |
|---|---|
| 文件树和失败恢复 | 中文 1484 × 824，浅应用配深终端，展开嵌套目录，项目名与根目录分行，长中文文件名截断，行尾状态可见，点击进入对应 UTF-8 预览。英文 1026 × 677 切换到目录不存在的项目，Git 和文件分别显示无效路径、缺失或无权限。补齐临时目录后点文件刷新，出现 `Recovered.txt`，无需重启。 |
| Git 索引 | 同尺寸中文截图，首个分组中心从 y≈323 到 y≈227，变更和历史与操作按钮共用一行，不重复显示总数。未提交的新仓库 3 个文件，点 `README.md` 的加号后取消，索引仍空。重开确认后 `git diff --cached --name-only` 仅此文件，取消暂存后恢复未跟踪，文件 SHA-256 一致。未执行提交或推送。 |
| 供应商和续聊 | 绑定第二项目的 Codex 配置，重开读取仅项目 2 指向配置 4，第一项目未变。历史页首轮触发 GPUI 的重复 hover 断言，移除关闭按钮重复注册后复测：主会话两条消息、正文与原生 ID 可见，续聊确认显示匹配的项目 2 和所选供应商，取消后可返回文件页。未启动真实 CLI 或发送历史内容。 |
| 统计、资源与双面板 | 英文浅色 1744 × 888 并排，1026 × 677 上下排列，Git 和统计可分别滚动，暂存确认时 Git 高度从 60% 增至 75%，取消后恢复。修正 `Running Running 0`、`Tabs Tabs 0`，复测每行只显示一次标签。中文资源卡检查系统、CPU、内存、网络及进度条，未把未关联的会话用量当作 0。 |
| 命令模板 | 中文「全部」2 项，筛选「项目」后仅 1 项，选择 `Workspace` 对应 `echo workspace`。从 1484 × 824 缩到 1026 × 677 后选中态保留，列表与表单上下排列。未向 Shell 发送任何模板。 |

格式、开发版构建、`cargo check --workspace --locked`、全目标 Clippy `-D warnings` 和 `git diff --check` 通过。新增树缩进与窄栏按钮空间测试。沿用 S3 的仓库内临时目录，工作区 404 通过、2 默认忽略、1 排除（需要仓库外临时目录的 `git::reader::tests::rejects_outside_paths_non_repository_and_external_filters`），不算全量通过。

未逐帧验证所有短暂加载态，未覆盖真实服务端续聊、真实供应商请求、跨屏及全部主题。仍沿用 v9，无数据迁移，未打包；回退先保存工作、正常退出开发版，再换回 S3 二进制。退出会结束运行中的终端，切换版本不撤销主动做过的文件、Git 或绑定操作。

# 1.5.4 · 2026-12-17 · GPUI 开发版 S3

[终端工作区](docs/GPUI界面迁移与验收.md) · Windows x64，CMD，独立 `FARDOCK_HOME` 与合成 v9 工作区。参照 `master@ef10c4a7` 的 `workspace-chrome.css`、`terminal-actions-panes.css`、`terminal-empty-tabs.css` 及对应终端组件。Mica 2.2.5 / DXGI 仅取扩展屏无遮挡的开发版单窗，120 DPI。正式版有遮挡且 DPI 不同，未操作或采集其工作区，不做同状态全窗评分。下表截图尺寸与坐标为物理像素，控件设计尺寸为逻辑像素。

| 场景 | 开发版复测结果 |
|---|---|
| W01 / W02 · 空态到四标签 | 1434 × 787，中文 Code 晴昼、独立深色终端、右侧文件面板。从空态打开 CMD，依次新建到 4 个。终端区留边约 7–8，标签栏从约 45 到 52，文件面板头从约 61 到 45，底部信息栏从约 42 到 35，对应留边 6、栏高 42 / 36 / 28。分屏头和分隔不再出现浅色应用底。F11 进入 1920 × 1080 后退出恢复原尺寸。 |
| W02 / W04 · 双窗格 | 选择已有 CMD 向右分屏，拖分隔条 x=668 → 758，最大化窗格再还原，仍有 5 个标签。两边分别提交 `echo 中文输入`、`echo 右侧XYZ`，各自有对应回显。深色英文、左工具栏、终端字号 18，选择已有标签向下分屏，放大还原，点击窗格关闭后 Esc，两个窗格仍在。 |
| W03 · 选区和焦点 | 跟随 Code 晴昼、底置标签，CMD 输出 80 行，拖选 Line69–70，上滚后首行从 Line60 到 Line36，出现回底按钮。关闭前确认开启，取消后仍有 5 个会话，当前终端可输入 `echo focus`。编号列表从第 5 项按下键循环到第 1 项，回车切换后原选区保留。 |
| W03 / W04 · 溢出复测 | 首版标签被裁却无按钮，改从滚动容器读取首末标签边界。5 个同名 CMD 在深色顶栏向下弹出、浅色底栏向上弹出，按钮和列表不再重叠。末页箭头原本仍亮，改用实际滚动上限，1184 × 792 底栏复测末端变淡；拉宽至 1634 × 792 后 5 项全部可见，翻页和列表按钮消失。 |

`cargo fmt --all -- --check`、开发版构建、`cargo check --workspace --locked`、全目标 Clippy `-D warnings` 通过。新增标签溢出、主题明暗和网格坐标测试。工作区测试在仓库内隔离临时目录运行，403 通过、2 默认忽略、1 排除。排除项 `git::reader::tests::rejects_outside_paths_non_repository_and_external_filters` 需要非仓库目录；在仓库外单独重跑时，创建临时目录被系统拒绝（错误 5），未通过，未修改 Git 逻辑或测试。

未验物理输入法组字和取消（仅定向 Unicode 输入）、真实 Ctrl + 滚轮缩放、AI CLI 全屏 TUI、跨屏及贴靠。保留共享标签栏与双窗格上限，不代表原版多窗格功能等价。S3 未新增持久化字段、未打包。回退时先保存工作并正常退出开发版（终端进程会结束），切回 S2 二进制，不需改写 v9 配置。

# 1.5.4 · 2026-12-17 · GPUI 开发版 S2

[工作台骨架](docs/GPUI界面迁移与验收.md) · Windows x64，参照 `master@ef10c4a7` 的工作区布局、项目栏和树样式，沿用 S1 正式版标题局部。Mica 2.2.5 仅取扩展屏已核对句柄、遮挡及路径的开发版，120 DPI，独立 `FARDOCK_HOME`、合成 v9 项目和供应商。以下是开发版操作实测，不是同 DPI 正式版全窗评分。

| 场景 | 参考与复测结果 |
|---|---|
| W01 · 空树、标题 | 1184 × 792，标题下边界 y=32，紧凑与舒适项目头下边界 y=88 / 98，折合高度约 26、45 / 53 逻辑像素。无多余「工作台」。空树引导居中，「快速添加项目」进入新增终端表单，Esc 取消。展开栏「新建」仍行内建目录。 |
| W05 · 收放与布局 | 原先折叠直接隐藏，另有 4 像素占位。改为 248 展开、64 折叠，120 DPI 实测约 310 / 80 物理像素，边界命中区不再另占宽。首轮覆盖头尾的白条已改为透明。1026 × 677 自动折叠，从折叠栏新增目录，输入并回车后可见。拖窄越过阈值没有把 64 写成展开宽度。 |
| W05 · 长名、右停靠 | 深色英文右栏 168 逻辑像素，嵌套长名和供应商截断，悬停可见独立置顶和启动按钮，点击置顶计数从 0 到 1，滚动到底可见最后一项。切换 Open 显示空筛选和返回全部。左栏供应商提示起初遮住本行，移到行下后复测按钮和徽标同时可见。 |
| W05 · 拖放与编辑 | 右键空目录行内改名，拖项目至嵌套目录前，检查预览、插入线和重启后顺序。首次行间 2 像素误命中根目录，修正后空目录落在同父节点的两项之间。非空子树移入该目录，子项目保留原父节点；将项目拖出树松开取消。核对合成数据的层级、顺序和路径不变项。 |
| W05 · 最终构建 | 重启保留 64 宽折叠栏。点击根目录回到展开树，子树层级与改名保留。布局菜单切换右停靠，拖到 168 后再拉回 268；切回左停靠并完全隐藏，终端角落按钮能恢复 268 宽项目栏。 |
| Windows 窗口 | 定向移动悬停点后，标题空白、布局、最小化、最大化、关闭的 `WM_NCHITTEST` 分别为 2、1、8、9、20。系统命令最大化再还原，1184 × 792 → 1920 × 1020 → 1184 × 792。未用全局鼠标实际拖窗或双击。 |

格式、开发构建、`cargo check --workspace --locked` 和 Clippy `-D warnings` 通过。沿用 S1 的隔离临时目录，400 项通过、2 项默认忽略；因目录处于仓库内，排除 `git::reader::tests::rejects_outside_paths_non_repository_and_external_filters` 1 项，未修改该用例。

未验：真实窗口拖动与贴靠、活动会话在拖放时的连续性、原版同状态全图。待用户验收。工作区仍为 v9，`workspace_layout.sidebar_collapsed` 可缺省；旧版忽略此偏好。回退时退出开发版、换回先前二进制，无需清空项目；旧版会将超范围宽度限制在 196–400。没有修改或打包正式版。

# 1.5.4 · 2026-12-17 · GPUI 开发版 S1（用户已验收）

**用户验收补修 · W01**：对照 `master` 的 `TerminalTabsView`，删除 GPUI 空态额外的 49 逻辑像素标题行。Mica 复测 120 DPI、1184 × 792，终端顶边从 y=93 移至 y=32；收起项目栏、点击角落按钮恢复后仍为 y=32。格式、`cargo check` 及标题栏、标签、停靠、树相关的 22 项测试通过。运行中程序占用导致 Cargo 最后复制及重链未通过；从本轮已链接、实窗验证的产物更新开发版，核对 SHA-256 相同。未操作安装版。

范围：[主题与基础控件](docs/GPUI界面迁移与验收.md)。`clim-gpui@dc706097` 加本地改动，参照 `master@ef10c4a7`。Windows x64，Mica 2.2.4 DXGI，按路径、PID、句柄区分同名程序，确认遮挡后只取安装版的干净左上区域。开发版在扩展屏用独立 `FARDOCK_HOME` 及合成 v9 数据。`GetDpiForWindow` 实测安装版 96 DPI、开发版 120 DPI，后者取图 1184 × 792 和 1026 × 677 物理像素。两版仅局部对色，非等尺寸全图配对。

| 检查 | 实测与判定 |
|---|---|
| W01 · 中文、紧凑、精致图标、Code 晴昼 | 改前标题、项目头、列表和底栏都是 `#EBEDF0`；改后 5 × 5 中位数依次为 `#FFFFFF`、`#F3F5F8`、`#FFFFFF`、`#F3F6F9`。正式版标题 `#FFFFFF`、项目头 `#F3F5F9`，最大通道差 1。开发版标题结束于 y=32、项目头结束于 y=88，折合约 26、45 逻辑像素。通过。 |
| W01 / P01 · 控件 | 「新建」常规、悬停、按下分别为 `#0969DA`、`#0755B1`、`#06448E`。首轮按下与悬停通道仅差 2，调整后重测。松开出现蓝色焦点边框和插入点，布局按钮变淡；英文窄窗另用定向 Esc 取消，焦点框消失。通用页选中主题有底色、描边与勾选。通过。 |
| W03 · 明暗与独立性 | 中文实例中切至 Code 深空，重启保留，主色 `#75BFFF`；独立 One Dark 底 `#282C34` 与经典侧栏 `#0A0A0A` 未变。切回浅色，从设置选 Nord 雪原，关闭重开实测主色 `#356779`。英文窄窗、经典图标、自选 Microsoft YaHei UI、侧栏及终端均跟随，空工作台与工具栏同步 `#F5F7FA → #1F1F1F → #F5F7FA`，独立预设 Dracula 和自选字体仍保留。通过。 |
| 配色数据 | 对 `themes.css` 逐项比对 24 × 11 个角色色（SaaS 取覆盖后的高层和最高层）；比对 `terminalThemes.ts` 的 24 条映射和 19 × 20 个色值，含标准与高亮 ANSI。测试覆盖旧索引、序列化回读、独立预设、颜色覆盖、低对比回退及字号独立。通过。 |

格式、`cargo check --workspace --locked`、开发构建和 Clippy `-D warnings` 通过。S1 相关 33 项通过。全量回归有环境限制：系统临时目录对测试进程拒写（错误 5）；使用仓库内 `target/s1-tmp` 后，Git 用例 `rejects_outside_paths_non_repository_and_external_filters` 的非仓库样本被识别为本仓库子目录。排除此项复跑 398 通过、2 个需本机 Codex 的用例默认忽略。未修改 Git 逻辑或测试。

未验：安装版无遮挡同状态全图、相同 DPI 字体基线、150% 缩放、真实 IME 组字和活动 PTY、分屏全流程。不是 S2–S6 的通过声明。仅开发版，未打包。存储仍为 v9；回退时退出开发版、换回上一开发二进制即可，无需重置偏好。旧版按原色值渲染同一索引。
# 工作台工具栏与应用资源 · 1.3.11 同版本重打 · 2026-12-17 · Windows x64

- 源码 `566d825`，release 编译 50.77 秒，打包与校验 15.07 秒。安装器与程序版本、NSIS CRC、便携 ZIP 内程序与许可校验通过。安装包 SHA-256：`7B052E0F2D922E465238FC15A85D339FA687274C9B53D920B23C57C767A303E2`。
- 隔离 NSIS 使用上一份 1.3.11 便携包内程序和本次 release 程序，逐次核对同版本覆盖前后的文件内容、快捷方式和资源管理器入口，模拟 v10 工作区在覆盖和卸载后均保持原样。未运行正式安装器。1.3.10 两个文件哈希不变。

- 左侧扩展屏、隔离数据目录、改名测试程序。右侧不再显示语言和主题按钮；从通用设置切换浅色、英文后返回工作台正常。未开启整机 GPU 和显存字段，持续悬停应用内存时 GPU 使用率从 0.27% 更新到 0.50%。按测试 PID 独立读取 Windows 性能计数器，专用 28.66 MiB、共享 1.52 MiB 与卡片读数一致。点击后主进程工作集由 79 MB 降至 22 MB，专用显存仍为 28.66 MB。数值是测试实例当时的采样，不代表固定开销。
- 恢复正常启动入口后通过 fmt、locked workspace check、dev build、全目标 Clippy。测试 444 通过、4 忽略，含 PID 前缀碰撞、多适配器合计、最忙引擎、无效采样与实测零值区分。未在无 GPU 计数器的设备上实测。Token 数据源及统计逻辑未变。

# 代理配置 · 1.3.11 同版本重打 · 2026-12-17 · Windows x64

- 源码 `db13172`。release 编译 126.72 秒，打包与校验 34.79 秒。安装器和程序版本 1.3.11，NSIS CRC、便携包程序与许可逐字节比对通过。替换同名两份产物；发行目录仅保留 1.3.11、1.3.10 两版，后者哈希不变。
- 隔离 NSIS 测试：先安装同版本替代载荷，再用这次 release 程序覆盖；安装后程序与原件一致，快捷方式存在，模拟工作区在覆盖和卸载后均不变。未运行正式安装器，未修改用户安装。新版安装包 SHA-256：`DCF03C62BB04681AD86C920CC4C08495CFA579E20A17882B9A9070DF6C5B8403`。

- 对照 CLI-Manager 的 ProxySettingsPage、ProxyEndpointFields、ProxyCopyFromMenu 与 proxySettings 复核。工作区 v9 → v10 验证原件逐字节备份、旧规则读取、禁用保留、独立草稿、复制排除自身、NO_PROXY 回环保护、非法端口、认证密文篡改失败。回退需关闭应用，保留新文件后用原版本备份恢复。
- 左侧扩展屏隔离工作区，测试构建只临时指定屏幕和初始页面。中文深色、英文浅色，窄窗与宽窗检查布局；空地址启用被拦，使用本机临时 TCP 监听验证测试按钮，复制至 Codex、键盘选 SOCKS5H、填写模拟认证并保存。重开核对认证遮罩与自动选中、切换 Agent 保留草稿、还原、直连保存和从 SSH 页切回；隔离 JSON 不含模拟用户名和密码明文。
- 正式开发入口恢复后，fmt 检查、locked workspace check、dev 构建、全目标 Clippy 通过。workspace 测试 441 通过、4 忽略、0 失败（4 线程）；含真实 CMD/ConPTY 读取代理变量和本地 CLI 替身。TCP 测试只验证端口可达，不验证代理认证或转发。未连接外网代理、真实 SSH 或 WSL，未逐一运行 13 个 CLI。

# 终端快捷键 · 1.3.11 · 2026-12-17 · Windows x64

- release 增量编译 51.98 秒，打包脚本命中缓存 1.58 秒，打包与校验 15.44 秒。安装器及程序版本 1.3.11、NSIS CRC、便携 ZIP 载荷和许可逐字节验证通过。用 1.3.11 参数及替代载荷运行隔离安装、升级、右键菜单、快捷方式、卸载与数据保留回归；未运行正式安装器。
- 验证截断安装器和错版本 ZIP 均被拦截；隔离目录测试按版本号排序、跳过回打旧版、不删无关文件。正式打包校验后移除 1.3.5–1.3.9 的 10 个文件，1.3.10 两个 SHA-256 保持不变。

- 第二次实窗检查发现虚拟列表项选中背景只覆盖文字宽度，修复后复测整行选中与右对齐快捷键。通过 GPUI 向终端网格派发右键，确认无选区打开菜单，复制禁用、粘贴可用，Esc 返回原标签。测试入口已移除，未打包或改写安装目录。

- 对照 CLI-Manager 的 `useKeyboardShortcuts`、`useXTermController`、`useTerminalInput`、`terminalKeyRouting`、`CommandPalette`、`XTermView`。原先默认 Ctrl+C 在编码前没有检查选区，随后 `Session::input` 清选区并写入 PTY；修复位置在聚焦会话的输入分发，不修改普通控制键编码表。
- 左侧扩展屏、隔离工作区、真实 GPUI + CMD/ConPTY：Ctrl+A 只选中测试命令，Ctrl+C 取到完全一致的文字并清选区，模拟按住后的重复，按 Enter 仍执行刚才的命令并生成标记。另一条无选区命令在 Ctrl+C 后再按 Enter 未生成标记。为避免覆盖用户剪贴板，仅把测试程序的最终剪贴板写入替换为内容断言。验证 Ctrl+F 与 Esc、Ctrl+P 后方向键及 Enter 新建、Ctrl+Shift+T 和 Ctrl+W，关闭子标签后回到原会话。
- 网格与隔离 ConPTY 测试覆盖宽字符、软折行、输入替换、历史选区保护、无回显、Codex Shift+方向键让行、快捷键冲突和旧配置回读。未逐一实测真实 AI CLI、SSH、中文输入法候选态或所有键盘协议组合。首次全量并行测试中既有的 PTY 快照退出清理用例超时，单独复跑通过，限制为 4 个测试线程后全量通过（427 通过，4 忽略）。

# Codex 审核记录 · 1.3.10 · 2026-12-17 · Windows x64

- release 增量编译 54.22 秒，打包 16.00 秒。主程序与安装器版本均为 1.3.10，NSIS CRC、ZIP 完整性和解包后的主程序与许可声明逐字节比对通过。1.3.9 两个发行文件的 SHA-256 未变。以 1.3.10 版本参数和替代载荷运行[隔离安装回归](scripts/test-installer.py)，安装、右键菜单、快捷方式、更新、静默卸载及数据保留通过；未运行正式安装器。
- 1.3.9 同一供应商连续启动实际得到不同的随机 profile，原进程退出即清理。改为复用选定 Codex Home 下的 `fardock-p-*.config.toml`，按 FarDock 数据目录、供应商 ID、实际模型供应商表名、接口地址及密钥变量名隔离。模型和密钥值不参与命名。旧随机文件不导入，第一次可能需要重新审核。
- 本机 Codex 0.178.0，隔离 Home、回环端点、合成 Stop 命令，ConPTY 连续三次启动：首次提示审核；用合成的已确认记录模拟 Codex 保存后不再提示；改命令后重新提示。没有操作实际用户的信任选择。另测运行中 Hook 安装与移除、长配置和图片粘贴。未向模型提交请求。
- 单测覆盖禁用、撤销、项目受信和拒绝、忽略供应商自带信任、更新模型、跨供应商与续聊隔离、并发重开、大文件、硬链接及损坏内容保护。首次 Windows 原子替换遇到共享冲突，改用允许末级目录发布但不共享删除的句柄后通过。写入前复核原件，不能保证与其他进程同时修改时的跨进程原子比较交换。
- fmt、check、Clippy、开发构建通过；常规测试 414 通过，4 个默认跳过的本机 Codex 用例单独通过。未修改用户安装、凭据或原生配置。无需迁移工作区；旧版回退时不会使用新 profile，卸载或回退均不自动清理 Codex Home。

# 1.3.9 · 2026-12-17 · Windows x64

- release 增量构建 65.91 秒，打包 19.28 秒。安装器和主程序版本均为 1.3.9，NSIS CRC、便携 ZIP 完整性和解包后的主程序、第三方声明逐字节比对通过。1.3.8 安装包和便携包 SHA-256 均未变化。
- 以 1.3.9 版本参数运行[隔离安装回归](scripts/test-installer.py)，覆盖安装、资源管理器菜单、快捷方式、更新、静默卸载和数据保留。使用临时注册项及替代载荷，未运行正式安装器，未覆盖日常安装。

## 终端鼠标

- 对照 CLI-Manager 的 TerminalMouseInteraction、useXTermController 和提交 18974c85。FarDock 原来左键只进入选区，Codex 0.178.0 实际开启了 MOUSE_MOTION 与 SGR_MOUSE，现由对应会话上报网格坐标，不匹配输出文案。
- 左侧扩展屏，真实 GPUI 窗口和本机 Codex，隔离 Home 与合成历史。测试目录过长导致 Codex 守护进程套接字无法创建，改用 `--no-daemon resume`。在终端网格派发鼠标移动、按下和松开，验证 previous messages 展开、Show details → Hide details → Show details、5 tool calls 展开五条再收起，Shift 拖选可读取文字。未调用真实 MCP 服务或提交模型请求。
- fmt、check、Clippy、开发构建通过；工作区 412 通过，3 个依赖本机 Codex 的用例默认跳过。测试覆盖模式开关、按下与释放、移动级别、坐标边界、滚轮编码、CMD 与回滚选区。未实测远程终端、跨屏拖动及每种 TUI 的滚轮速度。

## Codex 运行时 Hook 检查

- 修复前，托管 Codex 刚启动即检查可复现 I/O 错误，仅等 TUI 就绪后检查有时不复现。独立 ConPTY 用例复现写句柄导致的 Windows 共享冲突。改为启动前释放写句柄，保留临时路径到 PTY 结束，不放宽配置读写保护。
- 修复后，隔离目录运行本机 Codex，使用合成供应商和回环地址。验证启动即检查、TUI 就绪后读取 profile 覆盖、安装后待审核、移除后未安装，期间终端未退出，原配置与 profile 不变，退出后临时文件清理。未向模型提交请求、未替用户授信，未改动日常安装。
- 扩展屏 1344×872 GPUI 实窗：隔离配置模拟文件占用（中文深色）、无效 JSON（英文浅色），修复文件刷新后显示生效路径和未安装。权限拒绝仅验证错误映射。fmt、check、Clippy、开发构建通过；工作区 409 通过，3 个本机依赖用例默认跳过，其中新增的真实 Codex 用例单独通过。

# Hook 桥接与通知 · 1.3.8 · 2026-12-17 · Windows x64

- 对照 CLI-Manager 的 HookSettingsPage、事件卡片、通知派发、Codex 信任判定、terminalTabVisuals 和 05592075 / e6c1632e / 10c9ddbb。原来配置检查仅分组或按文件，事件总开关同时阻断通知与记录，标签只看未读状态。现在按事件检查注册，任务通知通道不再依赖历史来源，转录仍需单独核对。绿色侧栏灯保留，颜色不表示安装成功。
- 隔离目录，左侧扩展屏：第一次窗口未调到目标尺寸，点击未落在入口；调整窗口后重测进入 Hook 的侧栏灯与设置菜单均成功。1344×872 中文深色、898×612 英文浅色；点击 Claude Stop 铃铛只关闭提醒，不进入安装。点卡片进入确认，取消不落盘；确认后只写合成 Claude 目录的 Stop，检测为部分安装。此后补充了其余四种工具的确认弹窗、标签阶段颜色和悬停汇总，后几项未逐一复测实窗。
- 最终开发版以独立数据目录和临时通道运行 12 个进程检查。包括合成 Claude 配置产生的 PowerShell 回调（替换为开发版程序路径）、Codex 提问与本地命令过滤、Kimi 非 UUID 会话、Grok 失败、Pi 结束、Antigravity 被动回复与错误归类；无外部通道、显式外部通道、禁用通道和 Pi 外部拒收。核对事件文件不含输入正文和路径。合成回调不等于原生工具已加载。
- Cargo fmt、check、Clippy 全目标、debug build 通过；全工作区 407 通过、0 失败、2 个需真实 Codex 的用例按标记跳过。覆盖旧注册、按模块增删与回读、配置冲突、过期预览、备份、Codex 信任哈希、四种额外工具的注册往返、Grok 隔离、跨目标事件筛选、DPAPI 及 WinHTTP 本机回环。11 种通知方式检查请求与响应，不向真实平台发送。代码索引刷新未覆盖 integration 目录，以实际入口、差异、测试和回调为准。
- 未覆盖真实 WSL 写入、六种 CLI 全生命周期、真实三方服务、Windows 桌面通知显示与声音硬件。多文件写入会先比对快照和保留原件备份，并非跨文件原子事务。回退前用当前程序移除托管 Hook，必要时核对同目录备份，特别是 Codex 全局功能开关与 Grok 隔离项。未覆盖日常安装和原生配置。
- Windows x64 release 增量构建 82.87 秒，打包 20.08 秒。主程序和安装器版本均为 1.3.8。NSIS CRC、便携 ZIP 完整性、主程序与第三方声明逐字节比对通过。1.3.7 两个旧包的 SHA-256 均未变。
- 用 release 主程序复测上述 12 个合成回调，全部通过。以 1.3.8 版本参数运行[隔离安装回归](scripts/test-installer.py)，覆盖安装、资源管理器菜单、快捷方式、更新、静默卸载及保留数据。测试使用替代载荷和临时注册项，未直接运行发行安装包。

# 1.3.7 · 2026-12-17 · Windows x64

- 对照 CLI-Manager 1.5.4 本机构建生成的 NSIS 脚本、安装钩子、进程清理和 externalOpenTerminal 入口。FarDock 旧脚本选首个非系统固定盘，只有开始菜单快捷方式；没有版本维护页，数据清理在删除主程序后才询问。
- 在独立 Windows 桌面运行实际 NSIS 向导，测试包仅重定向安装路径、快捷方式和注册项，使用隔离载荷。F 盘启动首次建议 F 盘，改为中文含空格目录后安装；完成页两个复选框默认选中，分别取消可生效。模拟已装版本，验证同版修复和进入卸载、升级先卸后装保留数据、降级警告与继续、卸载默认保留和勾选删除。未改动正式安装。
- [自动回归](scripts/test-installer.py)覆盖同目录运行、无关文件拒绝、两类菜单命令、开始菜单与桌面快捷方式、保留其他同名文件、更新和静默卸载。另测 /P、/NS、/UPDATE 和静默降级拦截。隔离安装使用正式 release 主程序验证完成页立即启动、占用时静默中止、交互请求正常退出再修复。首次测试发现输入法辅助窗口抢先收到关闭消息，限定实际程序路径和 GPUI 主窗口类后复测通过。
- 隔离工作区、真实 GPUI 两进程，带空格和中文的本地目录先冷启动，再由已有窗口接入；核对两次 Shell 启动记录、第二进程退出。单测覆盖盘符根目录、非法路径、窗口范围、队列上限和释放。未在日常使用的 Explorer 中注册或点击右键，未测网络盘、英文系统、多 DPI 和更新时有未保存终端的确认操作。相较原版临时标签，FarDock 按路径复用或新增项目。
- fmt、check、Clippy、开发构建通过；常规测试 393 通过，另 2 项本机隔离 Codex 测试单独通过。release 初次增量 Cargo 70.23 秒；最终重包复用 release，Cargo 4.35 秒、打包 27.73 秒。NSIS CRC、ZIP 完整性和解包后的程序、许可证字节比对通过。未签名。工作区仍为 v9，回退前保留当前 data 并使用兼容备份，见[本地数据与卸载](README.md#本地数据与卸载)。
- SHA256：安装包 `091E81CC6ADF29D40B8E2BA0B6B62822BA1336001401C12C5347500738131554`；便携包 `80C6E99AD5927C3FC0F07D419846431762B346A42A4B6ADD197ABE7233A008E4`。

# 1.3.6 · 2026-12-16 · Windows x64

- 对照 CLI-Manager 的 ConfigModal、projectStartupCommand、startupCommandText 和 terminalLaunch。原来缺失项目命令字段，普通 Shell 与按项目启动也未区分；供应商校验仅接受 HTTPS 或回环 HTTP。
- 扩展屏、独立工作区，GPUI 实窗验证编辑回显、保存不执行、CMD 多行续行及环境变量、启动执行一次、重复打开和新建空白 Shell 不重复。用隔离的 conda.cmd 替身与真实 CMD、Python 核对串联执行，不代表验证了实际 Conda 环境。PowerShell、Bash 续行仅测文本转换。
- 非回环 HTTP 使用合成数据，实窗验证未授权拒绝、勾选后保存。测试覆盖 DPAPI、换地址失效、绑定、重载与 CLI 启动配置；请求验证限回环服务，未连接实际供应商。v8 升级测试核对原字节备份、v9 重读和非法组合。回退先退出并另存当前工作区，再用对应旧备份恢复，见[说明](README.md#本地数据与卸载)。
- 离线格式检查、check、Clippy、开发构建通过，常规测试 391 项通过，另 2 项隔离 Codex 用例单独通过。正式包复用依赖，Cargo 59.66 秒，打包 15.58 秒。核对主程序和安装包版本、ZIP 完整性、NSIS CRC，解压两份载荷与 release 主程序、许可文本逐字节一致。未在此轮运行安装、卸载或覆盖升级。
- SHA256：安装包 `7DBB76B7293E9B86CC48FECCDBB0056A41DE92B5FF97E45D0AB4A15968DC4DD7`；便携包 `4E967647FEE13CD1E17A70AE66119FAC34BEB2DF7771E767BA9F8E8D6BDB62F0`。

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
- 左侧扩展屏测试窗口，隔离 HOME 与模拟 Codex 配置。分别提供空配置、仅子代理组、子代理和任务两组，实际检查结果依次为 0/2、1/2、2/2。采集灰、黄、绿共 42 帧，三色中心像素亮度均发生变化；点击灯进入 Hook 设置。只检查本机配置，不判定 CLI 已信任，不自动重装。未修改真实 CLI 配置。
- 首次实窗发现按钮重复设置 hover 会触发 GPUI 断言，改成每个按钮只注册一次；复测通过并移除临时入口。

# 历史会话第二轮与本地数据 · TEMP · 2026-12-16

- **Windows 开发版**：fmt 检查、workspace check、Clippy 全目标、379 个常规测试通过；忽略的 2 个本机测试串行通过。已构建 `target/debug/fardock.exe`。未关闭用户运行的旧预览版，未打包、安装或卸载。
- **实窗**：左侧扩展屏 1344×872 独立 GPUI 测试窗口，仅向测试 PID 派发事件并截图，覆盖命名页、来源卡片、12 项来源选择、恢复确认。在隔离的 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR 中创建 108 条合成记录；第一次确认删除后主列表 100 → 99。第二次运行同一隔离目录，关闭再打开时直接显示 103 行（含日期标题），未启动索引请求。取消再确认删除另一条，核对原路径消失，点击检查、执行、确认后同一路径恢复。测试入口已撤除。
- **数据层**：覆盖重启后复用加密元数据、不改写相同缓存、损坏重建、文件变化、来源切换和搜索；Codex 祖孙顺序、拒绝错误父链、独占失败、硬链接、拒绝覆盖、清理保护与清单导出。验证安装旁 data 路径和环境覆盖、标准来源同步 Hook 但不修改启动 Home。新加 10 种来源使用合成格式测试，OpenCode 用 Windows 系统 SQLite。智能标题测试使用本机回环、假密钥，覆盖 Claude Messages 和 Codex Responses。
- **边界**：原版历史单删、批删均有确认，不做无提示移除。缓存未引入常驻文件监听；来源存在旁置文件或 WAL 时会重新读取。NSIS 正式 / DEV 均通过预处理，脚本以测试输入解析到末尾后主动停止，未生成安装文件。未实测安装升级、真实账号、所有 CLI 版本、真实工作区迁移或中文 IME。旧版路径不会自动导入；切换或清理构建目录前先备份 data。参见[数据与回退](README.md#本地数据与卸载)。

# 历史来源与会话工作台 · TEMP · 2026-12-16

- **自动化**：移除临时入口后 fmt、workspace check、全目标 Clippy 通过，常规测试 365 通过，另 2 项本机 Codex 用例串行通过。首次并行包含忽略项时，多图粘贴用例在 Codex 0.178.0 显示两张图后将后两条路径当成文本，未等到第四张；串行复测未复现，未改粘贴代码，仍有时序风险。
- **构建**：开发版链接成功，但旧开发进程占用 `target/debug/fardock.exe`，Cargo 最后替换文件时报 OS error 5，原进程和文件未动。将本次链接输出复制到 `target/debug/history-preview/fardock.exe`，二者 SHA-256 相同，未打包。退出旧实例后可重新执行 `cargo build --bin fardock` 更新常规路径。
- **入口**：Windows 左侧扩展屏，独立工作区、Codex / Claude Home 和 CMD。定向向无焦点 GPUI 测试窗口派发鼠标和按键，仅截取测试 PID。右击项目 → 会话历史进入工作台，项目及默认 CLI 正确；测试窗口关闭历史后原 CMD 仍在。查看设置、项目下拉、卡片右键、批选和取消。测试入口已撤除，未操作原版窗口、系统剪贴板或真实历史。
- **布局**：1344×872 深色；分栏由 276 拖至 326；898×612 浅色英文核对单栏详情。首次布局视口为零时直接 reveal 会把父项滚出窗口；GPUI 0.3 在首次布局和改宽时还会清空离屏高度提示。修复后再开父项仍可见，点击列表滚动轨道从第 0 行移到第 71 行，再回第 0 行。
- **合成记录**：100 个主会话、8 个子会话。展开后列表增加 8 行。Ctrl+Shift+F 全局搜正文，Enter 选中，Ctrl+F 和 Enter 定位第二次命中，跨页高亮位于 1281–1440 / 1906。核对排序、别名和标签、收藏、重开读取、切换用量及八个详情视图。另用大于 4 MiB 的 JSONL 验证首尾搜索、偏移缓存耗尽回退、替换文件及取消。
- **来源与还原**：在同一隔离窗口另选一份合成记录，确认移除后主列表 100 → 99，原路径消失。选择备份、检查、确认还原后原路径恢复，来源中再次有 108 份 JSONL。测试覆盖关闭来源、文件占用、清单异常、同名冲突、部分成功。外部 CLI 不受进程管理，用户仍需自行关闭；批量非事务。
- **未覆盖**：真实账户和远端续聊、真实历史变更、其它 DPI 和中文 IME 组合输入。界面操作与状态切换混合验证，未逐一点击所有可见控件。支持范围和未等效项见[清单](docs/功能清单.md)。工作区新增字段有默认值，不迁移原 CLI 库；回退前先还原归档并备份工作区，旧版再次保存可能丢弃新偏好。

# 终端滚动、悬停与文件右键 · TEMP · 2026-12-16

- **Windows 实窗**：在左侧扩展屏，用隔离工作区和 CLI Home，向独立 GPUI 窗口派发鼠标、键盘事件。临时测试入口已移除。用户原来的开发进程保持运行；未操作真实项目或系统剪贴板。
- **回滚**：旧版只在绘制时画矩形，没有命中区。实测 CMD 输出 180 行，按住滑块偏移保持 70，移出轨道拖到 153，松手后仍为 153，点击 ↓ 归零，点击轨道到 129；全程未产生文字选区。两个 CMD 分屏点击右侧按钮，偏移从 [30, 140] 变为 [30, 0]。初次测试落点在滑块上方 2 px，实际触发轨道跳转；按实图校正后复测通过。备用屏和输出追加用终端网格测试，未覆盖所有 TUI。
- **详情**：悬停后移入卡片，超过离开延迟仍可见，打开菜单后消失。修复标签离开事件覆盖卡片进入事件导致提前关闭。验证 ID 缩略规则；未在真实 CLI 上核对复制结果或 SSH 卡片。
- **文件**：实窗验证目录、忽略、路径格式二级菜单、空白根、Ctrl 多选、右击保留选择、两文件复制到空目录、剪切移动、Delete 确认后 Esc 取消、新建并核对磁盘。初测发现淡化与行背景重复注册 hover 导致 GPUI 报错，已合并样式并复测。单测覆盖项目隔离、忽略保存重载、AI 树、路径、冲突、链接与禁止永久删除。未实删或调用用户回收站，未实点资源管理器和 Git 差异。批量写入不是事务，失败后需核对刷新结果；不支持跨项目文件剪贴板及确认覆盖。
- **构建**：移除临时入口后，fmt --check、check、clippy --all-targets、test --workspace -- --include-ignored（346 项）、build --bin fardock 通过。仅更新开发程序，不打包。

# 标签关闭 · TEMP · 2026-12-16

- Windows 隔离扩展屏，三个 CMD 真实进程。默认点 × 直接关；在终端行为页点击开关，读回 v8 配置；复测 ×、中键、Ctrl+Shift+W、Esc、点外部、英文浅色下置标签确认、右键关闭其他标签、目录停止开关两态和退出取消。使用 GPUI 定向事件及动作处理器，不操作用户窗口。临时入口已移除。

# 终端工作区与图片粘贴 · TEMP · 2026-12-16

- **根因与回归**：旧入口只读 `ClipboardItem::text()`，截图无文字。现在文件、图片、文字按类型分发；解码和临时 PNG 编码复用 GPUI 已依赖的 image 0.25，未增加第二套图片库。ConPTY 实测 Codex 0.178.0 初始化早期会把粘贴当文本，连发多张还会合为一段；等待就绪后每张独立输入并间隔 180 ms。用 `cargo test codex_accepts_screen_capture_as_an_image_in_conpty -- --ignored` 验证至 `[Image #4]`，包括中文空格路径。此项要求已安装兼容的 Codex。
- **扩展屏实窗**：隔离 FarDock、Codex 和 Claude 目录，未操作系统剪贴板、原版或实际账号。通过 GPUI 粘贴处理器注入合成位图、单文件和双图片文件，实际 Codex 依次识别到第 1、2、4 个附件；不提交模型请求。双 CMD 核对切换时取消、目标正确、关闭后临时文件清除且源文件保留。深层隔离路径曾启动异常，短路径通过，未覆盖所有安装环境。
- **交互**：用临时 GPUI 测试入口向测试窗口派发鼠标和键盘事件，并调用实际动作处理器。标题栏布局核对三标签、侧栏换边、标签下置、辅助面板隐藏、重启保留、恢复默认、英文浅色与 Esc。跨项目分屏核对右击非当前标签、改名、左右和上下分屏、交换、复制、批量取消和确认、拖排、拖分隔条至 61%。分屏绘制后输入不同标识，两边 ConPTY 分别只出现自己的文本一次。眼睛预览使用手动关联的合成主会话，实看标题、列表、代码块和雨景。
- **测试边界**：同帧创建分屏并立即输入时曾看见 CMD 换行残影；分屏绘制后输入未重现，尚未排除极快操作的重绘问题。临时测试直接退出 GPUI 曾触发线程局部存储析构异常，改走应用的确认退出和窗口关闭回调后完整通过。临时测试入口已移除。不包含物理剪贴板全链路、所有 CLI 实机、WSL 自定义挂载、SSH 上传、嵌套多窗格、保存原生续聊到侧栏、完整 GFM 或联网天气。
- **检查**：Windows 下 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo clippy --workspace --all-targets`、`cargo test --workspace --quiet -- --include-ignored`（329 项）和 `cargo build --bin fardock` 通过。仅开发版，v8 缺失字段取默认，未打包。降级前退出应用，恢复[旧工作区副本](README.md#本地数据与卸载)。

# 原生供应商长文档 · TEMP · 2026-12-16

- **复现与对照**：原 `allowed_field` 会拒绝合法的 `[mcp_servers.chrome-mcp-server.tools.chrome_navigate]`，编辑器还限 32 KiB，`codex_args` 又要求整份配置能通过 Windows 命令行。对照[原版生成与 Home 隔离逻辑](.trellis/research/gpui-migration.md)，改成分层合并与独立 profile。
- **Windows 实窗**：仅扩展屏，临时 GPUI 测试入口调用实际设置页、供应商详情、编辑器和 Ctrl+S 处理器，不操作系统剪贴板。首次测试夹具协议误填 `openai_responses` 导致无可编辑项，改成原生 `responses` 后复测。无效 TOML 未覆盖原件；随后保存 38,595 字节含 500 个附加工具的合成文档，关闭详情再打开，回显及 workspace.json 与输入一致。另测从磁盘重新加载、CRLF、超过 512 KiB 拒绝且原内容不变、嵌套凭据拦截、通用配置合并与 Claude JSON 快照。
- **实际消费**：独立 Home、合成密钥、本机 Codex 0.178.0。经 `Session::spawn_project` 和 ConPTY 运行 `mcp get`，读回禁用的合成 MCP 命令与数组，未执行 MCP 服务；原 config.toml 字节不变，退出后临时 profile 已清理。另用临时回环测试入口执行 `codex exec --ephemeral`，本机 /v1/responses 收到预期模型、测试认证、自定义头与测试输入，CLI 返回 0。
- **检查**：`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace -- --include-ignored`（311 项，含需要本机 Codex 的测试）、`cargo clippy --workspace --all-targets` 和开发构建通过。未测试真实 MCP 授权弹窗、线上服务、Claude 实机、旧版 Codex 或强制结束后的清理。仍为 v8，回退请恢复[旧工作区副本](README.md#本地数据与卸载)。

# 供应商文档与表单 · TEMP · 2026-12-16

- **实窗**：Windows 扩展屏，独立 FARDOCK_HOME、CODEX_HOME 与 CLAUDE_CONFIG_DIR，合成供应商、非生产密钥。核对表单和完整配置。实测编辑 TOML 注释、无效输入定位与禁用保存、切换文件与关闭时继续编辑/放弃、保存 auth_mode、改通用开关、返回实时差异、退出重开及切换活动密钥，读取工作区核对。Claude 新建表单保存完整 /v1/messages 地址、认证选择及自动生成的 JSON。修复取消后实时差异一直加载的问题。
- **真实启动**：临时测试入口读取上述工作区，经 LaunchProvider、Session::spawn_project 和 ConPTY 启动本机 Codex 0.177.4。起初空白 Home 有初始化交互，改用预置独立项目和测试 Home。补图同结构的 TOML 在传入 disable_response_storage 时出现 unknown configuration field；保留原文、从生效层和启动参数剔除后，同一份配置可发出请求。最终回环服务两次 POST 均核对 /v1/responses、第二把测试密钥、模型、Header 和 reasoning.effort=high。仅证明请求到达，不证明线上生成效果；测试服务不提供完整模型元数据，TUI 有警告。
- **自动化**：旧测试中反向 Tab 仍期望进入已移出表单的公共配置，已改为检查备注、专属文档顺序。移除临时入口后 cargo fmt --all -- --check、离线锁定 workspace check / test（307 通过）、Clippy 全目标 -D warnings、debug build 通过。新增测试覆盖完整文档往返与密钥保护、单独替换非活动密钥、模型生成与手改、差异脱敏、Body 白名单、Claude 子进程设置，以及回环模型发现认证。
- **边界**：本机配置只读比对受管字段，不写 CLI Home、不加载本机 auth.json 的凭据。未实现代理接管、跨协议转换和任意 Body 注入。Claude 的实际模型推理、真实账号、WSL、高 DPI 与中文输入法候选窗没有端到端验证。工作区仍为 v8，新增可选字段；旧开发版重新保存可能丢弃这些选项。未打包。

# 托管 Codex 供应商与原生续聊 · TEMP · 2026-12-15

- **复现**：Windows，本机 Codex 0.177.4，独立临时 Home、合成 JSONL、占位密钥和回环服务。相同原生历史，用 app-server 显式指定不同的 `modelProvider` 恢复，重现 `custom` → `fardock` 的 `-32600`。只把表名替换还不够：实测同名表深合并会把旧的模型目录和 Header 带到新进程；只有环境密钥时，`requires_openai_auth=true` 仍让 TUI 停在登录页。
- **修复验证**：临时测试入口经历史扫描、启动前复核、供应商快照与真实 ConPTY 启动本机 Codex（含 npm `.cmd`）。用新版本跑 5 组：原版 `custom`、旧 `fardock`、`team_old` 配单表推断与自定义 `env_key`、显式多表选择与 `OPENAI_API_KEY`、新建单表。四次恢复均显示历史标记，回环 `/responses` 收到含标记的请求，原合成线程新增消息；新建未带历史。五组均校验了测试认证与自定义头，未命中旧端点。开启模型发现时只访问新端点的 `/models`。Codex 自己在临时配置追加了屏幕阅读器检测标记，未替换供应商配置。
- **界面**：扩展屏独立工作区，深色中文和浅色英文，通过设置 → 供应商 → 生效配置核对表名、密钥变量、滚动和字段来源。未操作用户工作区、原版应用或真实供应商。回环服务未提供模型元数据，CLI 有回退提示；旧 `disable_response_storage` 在该版本被忽略。线上模型可用性、费用、WSL 与在已运行进程里跨供应商 `/resume` 未验证。
- **构建**：移除临时测试入口后，`cargo fmt --all -- --check`、离线锁定的 workspace check、301 个测试、Clippy 全目标 `-D warnings` 和开发版构建通过。仍为工作区 v8，未打包。

# 状态栏与 Hook 二次核对 · TEMP · 2026-12-15

- Windows 扩展屏 1574×973，深色中文，独立 FARDOCK_HOME、CLAUDE_CONFIG_DIR、CODEX_HOME 和四个合成配置根目录。对照状态栏与Hook。未修改真实配置，未打包。
- 三种状态栏均在隔离目录经界面确认写入。Claude 的命令用合成输入输出 DemoModel / 22%；Codex TOML 读回四个原生字段。Antigravity 保存叠加方案、重开、目录移到首位，确认 stack_with_default 为真，按写入参数调用 EXE，输出目录、模型、状态、22% 和输入 83，缺失输出项未伪造。
- Kimi 从关闭到启用，实测安装、移除、重装。初版移除最后一组后空 TOML 被误判冲突，修正后用原空文件复测已配置并增加回归。四种新适配分别向测试进程传递开始、停止，收件箱 8 条且不含合成提示词；Antigravity 返回被动响应。单测含配置往返、外部冲突、取消、过时原件拒写、非目标精度保留和事件状态变化。
- 开发中修正括号、TOML 数值类型、动态按钮文本和两项 Clippy 诊断。最终 cargo fmt --all -- --check、锁定离线依赖的 workspace check / test（294 通过）、debug build、全目标 Clippy -D warnings 通过。
- 未实测真实 CLI、WSL 发行版写入、音频硬件、Pi 加载与高 DPI。新增桥接仅本机直启、UUID 会话、任务事件；不接管授权，不接收外部终端或 WSL 的 Hook，不代管 Grok 兼容开关。无第三方推送、方案命名和导入导出，遇外部状态栏拒绝接管；非原版全量等效。
- 回退：工作区仍 v8，新枚举 Kimi 旧版本可能无法读取。试用前另存工作区。先在原 EXE 路径、同一环境移除所装 Hook 和状态栏，再回退工作区与程序；必要时停用 CLI 后核对同目录的备份再恢复。仅工作区回滚无效。

# 侧边栏复核与应用内存 · TEMP · 2026-12-15

- 对照 SidebarSettingsPage、settings.css、settingsStore、TerminalStatusBarSettingsPage 和 app_memory.rs。Windows 扩展屏隔离开发窗 1574×973，核对四列皮肤和八张统计卡、七张资源卡计数与工具栏、信息栏分组及内存悬浮说明。实测开启资源入口后看到 GPU 和进程排行；避免保存进程名截图。时间轴开关落盘，复测只保留单一入口。点击内存前后工作集即时读数 70 → 5 MB，不能保证持续下降。仅调用当前进程 K32EmptyWorkingSet；未在真实用户终端或高 DPI 上验证。
- 开发中发现时间轴入口重复、开关赋值间距触发 Clippy、信息栏分组括号缺失，均修正。最终 fmt 检查、离线锁定依赖的 check、build、workspace test（288 通过）和全目标 Clippy -D warnings 通过。新增旧布局、文件名提取和流式去重测试。索引排除 integration 子目录，计数器按源码和实窗复核。
- v8 旧 3/6 卡片按稳定 ID 扩展，保留原顺序和开关；旧程序不识别扩展布局，回退需还原试用前自行另存的 workspace.json。未打包。
- 仍有差异：工具和 Agent 卡显示本地清单、桥接开关及活跃子代理，不代表 CLI 已加载。变更仅取关联记录的 Codex 成功补丁和 Claude 编辑请求，不代表 Git 状态。趋势只取最近增量，非完整时间序列；项目用量仅匹配已选择来源中的工作目录。时间轴为 Hook 事件、后台任务为 Hook 运行/等待状态，不提供终端回放、全量后台作业或外部启动器精简模式。Hook 其他桥接和状态栏档案仍按下文边界。

# 工作区与集成 · TEMP · 2026-12-15

Windows 开发版，扩展屏 96 DPI，中文深色 1300×900、英文浅色 842×551。独立工作区、CLI Home、临时目录和替身进程，未操作原版窗口或真实账号。一次窗口最小化后停止该轮操作，另开隔离实例复测。

- Hook：关闭测试提醒，方向键和回车将 60 秒改为 61 秒。隔离 Codex 配置取消不写，移除任务组保留三项子代理事件，检查从 2/2 变为 1/2，备份与原件逐字节一致，重装恢复。分工具开关与折叠状态重开保留。替身通过独立通道调用开发版事件入口，任务开始、等待、从 PowerShell 点击返回 Codex、继续与完成提醒走通。
- 状态栏：Codex 搜索 branch，替身收到 -c tui.status_line 和四个字段。Claude 第二行添加输出、切 Powerline、拖排后核对保存和临时 settings 的命令；合成输入经开发版渲染出 ANSI Opus、35% 和第二行 $1.23。
- 侧边栏：GPU 拖首、隐藏系统项、已开启过滤空态与恢复、暖米纸同时显示 Git 和统计。深色应用下 Git 仍用黑底，改为按面板亮度取色后复测无 Git 的错误态。
- 终端信息栏：拖排今日 Token、切换显隐并核对落盘。合成 Codex 历史输入 1,253,000、输出 191,100，缓存 28,111 未重复累加；总量和 Codex 均显示 1.4M。修正费用小数过长后显示 $3.45。实机 GPU 和显存样本 38%、1.6 GB。

验证：cargo fmt --all -- --check、离线锁定依赖的 workspace check、test（286 通过，0 失败）、全目标 clippy -D warnings、debug build 通过。开发中补齐接口和锁文件，修复状态栏借用与格式问题；资源卡重排用例误将稳定 ID 当作下标，修正断言后复跑通过。未打包。

边界：未验证真实 CLI 版本、线上服务、系统提示音与闪烁、高 DPI 或其他硬件字体。仅本机 Claude Code / Codex；未覆盖其他桥接、外部推送、自定义音频、状态栏档案和全局安装、CPU 猫、Top 5 与完整趋势、推理强度和点击释放内存。

回退：仍为工作区 v8，兼容旧状态栏和信息栏字段，同版本不会自动备份，试用前另存工作区。若确认安装过 Hook，先在相同程序路径和 CLI Home 移除本次安装的组，再回退程序与工作区；仅恢复工作区不会撤销 CLI 配置。

# 工作台底部与设置入口 · TEMP · 2026-12-15

[对照依据](.trellis/research/gpui-migration.md) · [回退说明](README.md#本地数据与卸载)

- **环境**：Windows 扩展屏 96 DPI，隔离目录与合成项目，按测试 PID 定向操作，不控制原版窗口或用户终端。标准 `target/debug/fardock.exe` 实测中文深色、英文浅色，常规窗 1181×760 和窄窗 842×551。未打包。
- **设置**：项目 test 已绑定 Studio，左树仍有简称，全局目录没有目标提示或当前项目绑定标签。设置左下角不再显示返回按钮；右上角 ×、Esc 分别回到工作台。开关隐藏终端栏不影响侧栏，重启验证显隐。点备份、统计、Hook、设置分别核对入口，检查 Hook 灯随本地通知开关变化。
- **工作台**：空态、活动终端（本地 Codex 替身）、右侧面板和窄窗核对底部布局。旧默认布局载入后，合成记录 1,253,000 输入 + 191,100 输出显示 1.4M，缓存 28,111 未重复累加。英文浅色无来源显示 —。实机 Windows 速率计数器首帧无值，复采上行、下行、盘读、盘写分别为 2,178 / 9,264 / 156,284 / 596,721 B/s；数值随负载变化。
- **验证**：修复首次格式检查发现的区间语法错误后，`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo build`（增量 26.93 秒）、`cargo test --workspace`（275 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings` 通过，除 fmt 外均使用 `--locked --offline`。覆盖布局迁移与保留、速率起步与格式、跨日用量。
- **兼容与限制**：仍为 v8。读取旧 `info`，与旧默认完全一致才替换布局；自定义布局保留，新增项不勾选。写回 `terminal_info`，较早的开发版会忽略该字段；同为 v8 不自动备份，试用前另存 workspace.json，回退用旧副本。今日统计受已选来源、时间戳和读取预算限制。未测高 DPI、真实 CLI Hook；本地备份指示不是云同步状态。

# 供应商、MCP 与 Skills 复核 · TEMP · 2026-12-15

[对照依据](.trellis/research/gpui-migration.md) · [回退说明](README.md#本地数据与卸载)

- **边界**：仅 Windows 开发版 `target/debug/fardock.exe`（1.3.5 TEMP），没有生成或覆盖发行包。独立 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR 和合成工作区。扩展屏 96 DPI，校验测试 PID、窗口位置和非前台状态后定向交互与截图。中文深色 1510×960、英文浅色 842×551；图片为测试数据，部分截图裁剪或上下拼接。只读对照 CLI-Manager 源码和提交，未控制原版窗口。
- **供应商**：工作区默认 OpenAI · Studio 无法停用，DeepSeek 停用再启用核对落盘；悬停显示更多。通用 TOML 输入 `model = "shared"`，校验不保存；切侧栏出现放弃确认，Esc 后保存并重开。另用仅含本地测试替身的 PATH，从下拉选择 Codex，实际进程收到 `--profile studio`；在路由页确认改工作区默认为 DeepSeek，新建 Codex 进程收到 `--profile deepseek`，原标签保留 OpenAI · Studio。继承、模型映射、项目覆盖及密钥快照另由测试覆盖；没向真实供应商发请求。
- **MCP**：拖动后重开顺序 docs-index / calendar / tasks。两 CLI 独立选择。预览切换 JSON、TOML 与本地清单；外部内容不显示，也未新增备份。取消后原件不变。确认 Claude 写入、逐字节核对备份；Codex 确认前在测试文件追加注释，拒绝覆盖，重新预览再确认后保留外部服务和注释。关闭 calendar 后切到 Skills，选稍后处理，重启仍有待保存项且原生文件未变；再次切页、核对并确认，只移除 Codex 的 calendar，备份等于移除前文件，Claude 未变，自动继续到 Skills。另测从侧栏触发提醒和 Esc 返回。
- **Skills**：重排、重开、本地 SKILL.md 展开显示 2.1.0。行内选择 Codex 预览，取消未复制；确认后目标与源文件一致。单独修改合成目标，再次复制显示冲突、记录未写入，保留手改字节。通过 GitHub 公开接口实际安装 anthropics/skills 的 `skills/brand-guidelines`（main → `c82f95bc9d46711013adb11f692bcd915f559ce0`）至隔离库和 Claude 目录，核对正文相同；重启搜提交前缀只命中 1/4，展开显示来源、完整提交和复制记录。未声明版本不补造。
- **回归**：最初筛选 `al` 意外命中所有带 `local` 标签的行，排序测试失败。改为来源标签完整匹配，新增过滤后隐藏行不动、CLI 预览隔离、改名删除后待保存测试。新增只读预览时曾因 GPUI 元素类型不一致未通过检查，已修复。最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo build`、`cargo test --workspace`（271 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings` 均通过（除 fmt 外使用 `--locked --offline`）。最终增量开发构建 9.35 秒，非冷构建或打包耗时。
- **限制与回退**：仅非敏感 stdio 命令及本机 Claude Code / Codex；未测 CLI 真实加载、认证、高 DPI、中文 IME 和非 Windows。没有 Grok、HTTP/SSE、链接部署、卸载或自动恢复。通用配置采用转义输入与多行预览。工作区仍为 v8，旧版可能拒读新扩展字段；同 v8 不自动备份，试用前请退出并另存。回退用匹配副本；原生配置另按备份恢复，复制的 Skill 不随工作区回滚。

# 模型价格复核 · TEMP · 2026-12-15

[源码对照](.trellis/research/gpui-migration.md)。用户原图对照只存本机 `.codex/settings-audit-1215/`。只改价格页、识别与估算链路，未打包或覆盖发行版。使用 `target/debug/fardock.exe`，版本仍为 1.3.5 开发版、工作区 v8。**同为 v8 不会另做备份**，试用前退出并另存；回退用匹配版本的旧副本。[兼容与回退](README.md#本地数据与卸载)

- **环境**：Windows 扩展屏，96 DPI，按进程定向 PostMessage 与 PrintWindow；前台保护触发时停止，后续使用不激活窗口。独立 FARDOCK_HOME、CLI 目录、合成项目与历史；只读对照原版代码、提交与用户截图。中文深色 1510×960、中文深色与英文浅色窄窗（请求 820×540，含外框实测 842×551）。修复「…」再次点击重开及英文窄窗按钮折行，复测菜单开关、窄窗识别和同步候选；另检查滚动滑块、原价编辑、取消删除及 Esc 取消同步。
- **识别与同步**：空表首次读入 36 条参考价。4 个合成历史模型中缺价 3 个，搜索只剩 gpt-5.2，「同步缺失价格」仍请求匹配 3 个；本次公开 HTTPS 价表解析出 LiteLLM 5202、OpenRouter 435 条，匹配 2 个，no-price-sample 单列未匹配。下拉换到 azure/gpt-5.2，批量取消未写入候选，确认后共 38 条。另测单行刷新，批量报价过期被拒，重新同步当前范围得到 34 个候选后确认。
- **保存与重开**：另一个空工作区同步当前 36 个模型，确认 32 个、保留 4 个内置价；重启后搜源 ID 中的 gradient_ai 命中 3 条。首行来源 LiteLLM，源 ID 为 gradient_ai/anthropic-claude-3.5-haiku，四项金额 0.8 / 4 / 0.08 / 1，未报的缓存两项沿用旧值，磁盘记录含时间和缺项标志。未对真实用户数据执行修复。
- **费用链路**：隔离 CMD 标签手动关联合成 Codex 主记录，模型 claude-3-5-haiku，非缓存输入 3000、输出 1500、缓存读 3000；终端信息栏显示 $0.00864，追加使累计翻倍后约 4 秒变为 $0.01728。只计关联主记录完整行，含续聊前用量，不含子会话，不是全局今日统计。测试终端与窗口已关闭。
- **回归**：相同旧价和新报价输入，单条、批量分别验证未报缓存保留 0.25 / 3.75，明确 0 则覆盖为 0；写出再读，百万缓存读与百万缓存写合计分别为 $4 / $0。另覆盖清空不重建、旧表不混入参考价、双源失败与部分失败、日期版本与上次来源、识别 81 份而历史仍 80 份、重复/过大/取消、主记录半行和身份失效。每来源最多访问 8192 项、向下 4 层，单文件 24 MiB、扫描总计 128 MiB、用量最多 512 个模型，超限提示部分结果。
- **构建**：`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace --quiet`（257 通过、0 失败）、`cargo build`（开发版最后一次增量 14.27 秒）通过。Cargo 依赖使用 --locked --offline。未在真实账号上跑 CLI 自动采集或核对账单；断网用模拟源而非真实断网，未覆盖高 DPI、IME、所有主题或非 Windows。

# GitHub 安装 Skills、联网同步模型价格 · TEMP · 2026-12-15

[使用与回退](README.md#ai-与扩展) · [原版对照](.trellis/research/gpui-migration.md)。只做这两项，版本 1.3.5、开发工作区 v8 不变。未打包或覆盖发行版。main 无提交，origin/main 本地引用失效。

- Windows 扩展屏，独立 FARDOCK_HOME、CODEX_HOME、CLAUDE_CONFIG_DIR、合成项目及历史。开发版副本隐藏启动后按进程定位，用 PostMessage 和 PrintWindow 核对中文深色与英文浅色、1240×820 与约 830×590 窗口。前台保护触发时停止操作，恢复后台后继续。测试副本与临时数据已清理。
- 实际读取 GitHub 公开仓库 `anthropics/skills` 的 `skills/brand-guidelines`，提交 `c82f95bc9d46…`。核对错误输入、tree 链接、短名加子目录、取消重扫、F4 选择 Codex、正文与文件列表。第一次安装在单测与实窗均写入失败，最小复现为 Windows 目标父目录仅共享读导致重命名报错 32；改为发布时单独对父目录开放共享写、仍不共享删除，重新验证成功。入库、隔离 Codex、单独确认投放的项目 .agents 三处 SKILL.md 和 LICENSE.txt 分别核对 SHA-256 一致。重启后从 blob 链接重复安装，清单仍只有一个引用，隔离 Claude 中同名不同内容的文件未被覆盖。
- 实际同步 LiteLLM、OpenRouter，本次解析到 5202 和 434 条有效价格。实窗发现同源区域别名占满五个候选，调整排序及双源保留后复测。三个模型中两个有候选，确认前和取消后原价不变；下拉切换 gpt-5.2 到 OpenRouter，gpt-4o 使用 LiteLLM，确认一条覆盖、一条新增。无匹配的第三项保持原价。重启后来源回显，按合成历史 6000 非缓存输入、1500 输出、4000 缓存读复算为 $0.035。另测单行刷新、缓存复用、取消和窄窗单条预览。
- `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（249 通过，0 失败）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 通过；依赖使用 --offline --locked，应用实测访问公开 HTTPS 端点。单测另覆盖下载取消、危险路径与链接、Git 字节校验、写入冲突、重试、报价过期、单源和双源失败、免费变体及四类费率换算。
- 未连接真实账号，未执行下载的技能、验证真实 CLI 加载或核对账单。未做私有仓库授权、链接模式、自动更新或卸载；未实测 GitHub 限流、多包大仓库、弱网、IME 或高 DPI。Windows 之外未验证。

# AI 与扩展 TEMP 验收 · 2026-12-15

[操作与兼容性](README.md#ai-与扩展) · [原版参照](.trellis/research/gpui-migration.md)。本轮只更新开发版 `target/debug/fardock.exe`，Cargo 1.3.5、工作区 v8 不变，未制作发行包。仓库 main 尚无提交，origin/main 本地引用失效，无可比较的上游。索引抽查未命中新符号，使用 rg、源码、原版提交和运行结果复核。

- Windows 11 x64，三套合成工作区共五次启动。每次隐藏启动，再按 PID、HWND 确认位于扩展屏 DISPLAY2（96 DPI），定向 PostMessage、PrintWindow；前台保护触发时暂停，核对恢复后继续。中文深色 1594×922、829×593，英文浅色 829×593。使用独立 FARDOCK_HOME、临时目录、CLI 路径、项目及本地替身，未向真实账号或上游发送请求。测试实例和合成目录已清理。
- 供应商：同一「…」二次点击可收起、底部行菜单向上显示、键盘选项、复制生成新记录；工作区默认确认前及 Esc 不写。Claude 角色一键填充、Sonnet 1M、单独修改子代理、预览后保存，重启按子代理模型搜索命中。CLI Home 输入工具目录被拒，改选父目录后只检查不保存；保存不改历史，重开后单独采用来源，原合成 config.toml 未改。
- ConPTY → 替身 codex.cmd 实际回显手选目录下的 .codex 和 --profile studio；换工作区默认后，路由页显示旧 Studio / 下次 Prototype。通过新标签下拉再开 Codex，实际为 --profile prototype，原标签仍在。单测补充项目覆盖、删除保护、复制剥离密钥、Home 冲突与失效、Claude 子进程环境与临时文件、公共模型变化及单次映射。
- MCP 与 Skills：实窗逐项加参数、转 JSON、预览确认，复核工作区；未保存时点击侧栏和关闭设置被拦截，放弃后原定义在。受保护的 .codex 下模拟项目被拒；普通临时项目预览 1 项一致、2 项缺失，确认后 3 项一致，备份与原始字节一致。展开 SKILL.md、确认复制到 .agents/skills、比对文件，未写 .claude。未执行清单命令。
- 价格：合成 14,100 tokens；历史和供应商各产生一个缺价模型。用下拉及键盘切换来源，批量预览取消不变，重新确认后两个模型按各自来源落盘。另一工作区单条试算非法价格拦截，修正为 1.5 后，10,500 输入、1,600 输出、2,000 缓存读按 1.5 / 2 / 0.5 美元每百万估算为 $0.01995；删除分别测试取消与确认。开发中发现批量确认列宽挤在左侧、更多菜单二次点击重开、切分段标题跳动，修复后实窗复核。
- 最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（236 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 均通过。依赖使用 --offline --locked。开发中修复价格编辑借用、AppContext 导入、提示文字生命周期与测试模块顺序等编译和 lint 问题后重跑。
- **未覆盖**：真实 CLI 和供应商认证、实际 1M/角色支持及费用、原生目录选择器、剪贴板、中文 IME、高 DPI。本轮没有做全局配置接管、HTTP 中继和故障转移、cc-switch 数据库导入、在线价格同步或联网安装扩展。[具体范围](docs/功能清单.md)

# 子代理 TEMP 验收 · 2026-12-15

[使用及回退](README.md#子代理) · [原版代码和提交对照](.trellis/research/gpui-migration.md)。只更新开发版 `target/debug/fardock.exe`，Cargo 1.3.5、工作区 v8，未打包。后文旧版本的包、哈希和验证记录是历史快照，不表示当前保留有这些安装包。

- Windows 11 x64，扩展屏 DISPLAY2 96 DPI。四次启动分别使用隔离的 FARDOCK_HOME、CLI 目录、TEMP、Demo 项目和本地替身 `codex.cmd` / `claude.cmd`。窗口在非主屏后才定向 PostMessage 和 PrintWindow，操作时检查进程、窗口、范围和前台状态。一次检查未通过时停止操作，重新确认后继续。未向用户窗口输入、移动物理鼠标、操作真实剪贴板或更改真实 CLI 配置。
- 设置 → Hook：隔离的 Codex 配置检查后 Esc 不变；确认合并保留已有字段和 Stop 组，备份与原文件字节相同。三条命令均与替身使用的 PowerShell 调用一致。预览后改动文件，移除被拒绝且不追加备份；再检查并移除只去本程序的三组，原配置 JSON 等价。Claude 从无文件新建、移除后保留空对象和备份。英文浅色窄窗复核两个绝对路径，取消没有创建文件。未代为启用或信任。
- 真实 ConPTY → 替身 CLI → EXE 的 `--subagent-hook` → 临时通道 → 合成 JSONL → GPUI。只有启动事件不分屏；关闭开关并写入消息不弹，打开后收到事件才显示；追加、工具展开、执行记录、分支切换、Claude 同名 Explore / Explore #2、手动刷新链路和结束状态。Codex Stop 后延迟收起，手工重开不丢主终端。初测发现只读焦点时信息栏消失导致按钮偏移、退出有临时目录残留：保留信息栏、由主标签持有通道，复测窄窗关闭正常，后续三次正常退出临时通道目录均为 0。
- 中文深色 1594 × 922 / 829 × 593、英文浅色。宽窗手动切上下、窄窗自动上下。主终端保留 `KEEP-ME`；点只读区输入 `NOLEAK` 未送入主终端，关闭后可继续追加 `-AFTER`。历史显示 1 个 Codex 主会话、2 个子代理，可预览 Claude；在 Codex 标签重新关联时 Claude 记录没有「关联终端」，选 Codex 后回到原终端跟随，未新建终端。
- 最终 `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（217 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 均通过，Cargo 依赖使用 --offline --locked。覆盖归属冲突、继承信息、加密占位、未完成行、裁剪、页面切换后迟到、待定过期、备份和历史统计。开发中修复编译可见性和测试模块顺序问题后重跑。
- **未覆盖**：真实账号和 CLI 版本是否发出对应事件、实际启用与信任流程、原生文件选择器、真实复制和 IME、高 DPI。CLI 需具备相应 Hook 和标准会话文件；内容窗口有上限，不保证完整日志或敏感正文脱敏。不支持 WSL、远端、仅父转录或真实子任务的控制。[具体范围](docs/功能清单.md)

# 基础偏好 TEMP 验收 · 2026-12-15

当时仅构建开发版 `target/debug/fardock.exe`，未改包版本、未打包。当次核验 1.3.5 发行 EXE、ZIP、安装包的 SHA-256 与下方 1.3.5 基线相同。[原版依据和差距](.trellis/research/gpui-migration.md) · [配置回退](README.md#本地数据与卸载)

- Windows 11 x64，独立 FARDOCK_HOME、合成 Demo 项目和本机 CMD。按测试 PID 定向发窗口消息、仅截本次实例。扩展屏 DISPLAY2，96 DPI，1594 × 922 中文深色、840 × 596 中文窄窗、820 × 556 英文浅色。第三次启动检测到测试窗曾在前台，期间暂停定向输入；不能保证系统全程不切焦点。未操控原版、用户终端或剪贴板。
- 通用：开启低内存、刷新用量，实测 1,000 行上限提示与原 6,000 行设置并列；磁盘由单个 v7 变为 v8 和备份，核对旧文件字节相同。修正语言下拉把 Home/End 当作编辑键的问题，复测自动、英文和中文。
- 终端：禁用 WSL、添加具名本机 CMD、设为默认，验证新建和下拉。自定义 CMD 在 Demo 执行算式得到 7219。切回默认并停用自定义项后，已有两个标签保留，菜单隐藏；打开标签时移除受阻。重启回显禁用项，重进时重新检测；连点垃圾桶不直接删除，单独确认后相关记录移除。重新添加分配新 ID，右键项目「修改」设为显式 Shell；改全局为 CMD 后，受绑定保护且仍以项目 ID 对应的 Shell 启动。无效文件和空名不写入，修改后表单显示行内错误。
- 快捷键：Alt+P 改 F8，重启英文搜索 AI 可见 F8，单项还原。定向发送侧键按下和松开，实测两标签往返，保留原有输入。实际剪贴板复制、物理鼠标和 IME 未测。
- 模板：只填名称与描述保存全局模板，不显示填入动作；补上 `echo ${projectName}` 后仅向第二个 CMD 追加 `echo Demo`，未自动回车。切项目筛选为空，重启后全局命令还在。
- `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace`（186 通过）、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build` 通过。Cargo 依赖使用 --locked --offline。覆盖自定义 CMD 的真实 ConPTY 和项目环境、禁用/删除约束、路径和备份、作用域、冲突及存储统计。未启动第三方 Shell、真实 AI CLI 或 WSL；未实测系统文件选择器、注册表、跨屏拖动、真实备份还原。索引刷新仍有旧路径，使用 rg、源码和可执行验证复核。

# FarDock 1.3.5 验收记录 · 2026-12-14

Windows 11 x64，150% DPI，Rust 1.100.1 MSVC，8 jobs。对比正在运行的原版只取右栏，不发送键鼠事件；原版其他画面参考用户截图、源码和相关提交，不声称逐页操控过原版。[逐项差距](.trellis/research/gpui-migration.md#截图逐项复核)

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
- 静态检查过程中发现格式、测试模块导入和未使用导入，修正后全量复跑。收尾代码索引报告就绪但部分符号过期，使用源码、rg、测试和实窗核实。main 无提交、origin/main 本地跟踪失效，未同步、提交或推送。

## 1.3.5 产物

`scripts/package.ps1 -Profile release`，本地未签名。最后一轮复用依赖后 Cargo 25.28 秒、打包 12.20 秒；随后无改动 release 构建 1.87 秒，不代表冷构建。核对 EXE 版本 1.3.5、ZIP CRC 和文件清单、NSIS 解压载荷中的 EXE 和第三方声明字节一致。保留 1.3.4 两包，SHA-256 与上轮一致。

| 文件 | 字节 | SHA-256 |
|---|---:|---|
| target/release/fardock.exe | 21,059,072 | `36166EC91B3F75B6FFF184C632D9CCEC064F5B507FA9E27A289FAC162C42650B` |
| target/dist/FarDock_1.3.5_x64-portable.zip | 7,643,863 | `3AA7E5687D0B3EF809A69401863829678C1F7DC224B478AAD1A66D5B8C7A7A61` |
| target/dist/FarDock_1.3.5_x64-setup.exe | 5,526,311 | `DEA45BA054564F18B1BB577C9F3B5438ED4DD14390B9B5DF2B4865D7E35A48CC` |

# FarDock 1.3.4 验收记录 · 2026-12-14

Windows 11 x64、150% DPI、Rust 1.100.1 MSVC、8 jobs。全部用临时项目、隔离的应用目录、合成 JSONL 与替身 CLI，不读写真实账号和历史，不执行 MCP，不访问远程 Git。[逐图进展和缺口](.trellis/research/gpui-migration.md#截图逐项复核)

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
- 解压正式 ZIP，在 1180 × 760 逻辑像素窗口操作供应商详情：新建两条、禁用再启用、切换、移动、取消删除、三层切换、绑定；两次启动和重启后，Codex 替身依次写入 B、A、A 标记。删除当前项并指定另一条替代，最后一条仍有项目引用时按钮禁用。留空改名确认落盘。未拿真实账号或跨机器验证认证。
- 正式包右击非当前项目进入项目扩展，取消后无写入；确认后仅目标目录生成 `.mcp.json` 和 `.agents/skills/demo-skill/SKILL.md`，内容回读一致，当前项目 ID 和目录未变。下拉键盘选择另一项目重新预览。另由测试覆盖 `.claude/skills`、同名冲突、来源变化与链接。文件一致不是 CLI 已加载，未执行扩展；写入中断可能留下部分文件。
- 正式包窗口从右栏新建中文目录和文件，F2 改名后搜索并预览，重复创建提示冲突且原内容不变。Git 先取消再确认，独立 `git ls-files --cached` 确认仅指定文件进入暂存区，取消暂存后索引为空，原文件不变。外部进程在最后检查与 Git 取得索引锁之间修改同一文件仍存在竞争窗口。链接用例受 Windows 创建链接权限限制。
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

- 正式便携 ZIP 解压后运行，1180 × 760 逻辑像素、150% DPI。五组 17 页与文件树均由实际入口打开。合成 Git 工作区展开 src，核对目录图标、文件图标、箭头与 U 状态。项目右键有会话历史，区别于启动记录。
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

- 项目树实窗：同一路径六个项目，名称后分别显示「公司」「Amz」或不显示，悬停能看到完整的「Amz-东京」。检查长项目名截断、未绑定、置顶后重启和取消置顶、英文浅色 196 px 窄栏下的嵌套目录与不同 CLI。修复行路径提示遮住标签提示、异步追加供应商名后当前会话标签被裁切。另有单测覆盖默认工具不匹配时不显示。
- 右击非当前项目 test2 → 切换供应商 → 跟随默认 → 新增 → 单独绑定 → 改名，核对仅目标项目的 ID、当前项目保持不变、留空保留密文。重启点击 test2 的绿色按钮，测试启动器收到已保存的模型参数。单独占用 workspace.lock 后试保存：弹窗明确提示工作区不可写，文件字节不变。
- 从空目录新增供应商，分别用 Codex 裸回环地址与 Claude 带 /v1 地址，手动获取模型（GET /v1/models），键盘选择第二项，再逐行添加映射；保存后没有自动绑定，绑定后点新开，检查配置预览、请求与恢复跟随。核对工作区和进程参数不含测试密钥明文。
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
- 新建目录与右击菜单：空 v3 工作区，点「新建」直接行内命名，首次写回 v4 时逐字节核对旧文件备份。右击目录新增终端；CLI 和 Shell 分开选择；合成 codex.cmd 收到两个参数 `--model`、`demo` 和配置的普通环境变量，再开 CMD 核对环境。重启后编辑回显，改名保存。蓝色建目录入口在开发版另验。
- 项目菜单：运行中的项目改路径被阻止；另一同路径项目可以独立修改分组、路径、PowerShell，原会话仍在原路径输出。右击空白新增，输入不存在的目录报错。标签下拉切换 Git Bash 和 CMD 后分别核对输出文件。开发版和正式版均走过 Git Bash。
- Git 变更树 右侧工作区：临时 Git 仓库按修改类型筛选、展开/折叠、查看 README 未暂存差异。切到日志：核对六条提交、引用和相邻父子连线、作者、本地时间、父提交、右侧目录及每文件增删行数。依次折叠 git 子目录、src 整棵子树，再选另一提交和 develop 分支，内容同步改变，HEAD 保持 main。输入 Shell 搜索并选中结果，Esc 返回后原 CMD 命令未混入搜索词。另验英文浅色窄窗、空 HEAD、无提交时切换项目和标签。
- 命令模板：创建、保存和填入当前 CMD，确认未回车前未生成文件，按回车后输出是当前项目名。供应商目录：查看生效配置，应用后核对项目绑定 ID。检查 MCP、Skills 分页与默认 Shell 下拉，键盘更换默认值并核对配置。
- 调试阶段纠正了下拉偏移和 Git 列宽不对齐；供应商预览与基本信息页的应用按钮高度不同，按实测位置复跑通过。部分并发启动时 Win32 PrintWindow 返回失败，未当作截图成功；正式版 Git Bash 与空仓切换这两组改为串行核对进程、配置和输出文件。空仓无报错的视觉空态在开发版另有截图与单测佐证。
- 代码图谱：根目录重新索引后可检索 editor_pick、spawn_project、load_log、commit_file_row、append_tree 等新版符号；单独 src 索引 ready 但结果旧，未作为验收依据。SessionStart 实测载入 v1.3.0 功能清单。工作区 main 尚无提交，本地跟踪的 origin/main 不可解析，不能计算领先/落后。

## 供应商业务复测

**历史结论：v1.3.0 不具备原版的新增供应商能力，以下两处错误在 v1.3.1 已修复，见[新验收](#供应商与项目树)。** [原版调用链与验收边界](.trellis/research/gpui-migration.md#供应商业务复核)。使用 `target/release/fardock.exe`、独立的工作区与 CLI 配置目录，`codex.cmd` 替身只记录收到的参数。不使用真实账号、线上请求或用户配置。

1. **项目树和启动判断不一致**。同一目录建两个项目，默认均为 Codex。项目 A 只给 Claude 绑定 Claude-A，左树却在 Codex 图标旁显示 Claude-A；右栏 Codex 为「跟随 CLI 默认配置」，进程收到 `[]`。对照项目 B 绑定名称为 Codex-B 的 Codex 引用，确实收到 `--profile "nonexistent-b"`，并不代表 profile 存在。[树行](src/tree.rs)会跨工具回退，[启动](src/workspace.rs)则按实际工具查找。
2. **写入不可用仍提示已保存**。在临时工作区预先占用 `workspace.lock`，从右栏切换并新增 Example-A。顶部有配置占用警告，底部却先后提示「配置已切换」「已保存」。退出后配置文件字节没变；解除占用再启动，新增项和新绑定均不存在。[编辑器](src/editor.rs)及[绑定操作](src/providers.rs)没有等待[写入结果](src/workspace.rs)。应区分未保存、写入成功与仅本次生效。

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
- 工作台：核对中文暗色与英文浅色标题栏、最大化/还原、最小化/还原、带会话退出确认、折叠侧栏、窄窗、临时 Git 仓库未暂存差异。按顺序同步发送移动和命中消息，拖动、最小化、最大化、关闭四个区域连续四轮返回 2、8、9、20。异步模拟偶有命中客户区，GPUI 按当前悬停状态判定，未替代实体鼠标测试。同步探针后一次附加截图调用失败，标题栏状态和主题由独立的完整启动测试覆盖。
- 目录菜单：空工作区建两个目录并把其中一个拖入另一个；另从 v2 分组创建子目录、行内改中文名称、折叠、修改颜色、在目录内新增同路径终端。无效路径拒绝创建。按目录停止时取消后原 CMD 可输入，确认后再批量启动。删除目录后保留 8 个项目、6 条记录，直接子项提升一级。
- 拖放排序：拒绝移入自身后代，移动非空目录及其子树、拖至空白及标题回根、同级排序、移入单个项目、Esc 取消拖动和新建。期间活动 CMD 仍保留原变量。实测 v1、v2 原件备份；用拖动后的 v3 配置重启，核对顺序、父级与折叠操作，不自动重开会话。最初一次重启点击未触发断言预期的折叠，固定测试进程 DPI 上下文后同位置复测通过。
- 项目菜单：修正路径提示遮盖菜单项。右击另一项目取消后原 CMD 可输入；从同路径的另一个项目选择供应商，仅该项目变更。用临时 `codex.cmd` 核对新启动收到 `--profile "review"`，恢复跟随后不再带参数，切回原 CMD 变量不变。未调用真实 AI 服务。
- 设置 → 供应商：按名称筛选、Enter 打开详情、Tab 切换到生效配置，比较应用前后启动参数，点击应用并核对当前项目绑定变更。右栏快捷切换与独立设置共用绑定数据。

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
- 项目菜单：右击未激活项目后 Esc，原 CMD 仍接收输入；右键切换指定项目的供应商、克隆同目录配置并编辑分组，重启后单独取消绑定、确认与取消删除引用、置顶、移除副本。核对原项目与文件不受移除影响。通过菜单选中两个项目后批量启动，按项目清空启动记录，其他记录保留。
- 在子进程隔离 PATH 放置 `codex.cmd`、`claude.cmd` 替身。核对绑定时传入指定参数，恢复跟随后不再传入旧参数，切回原项目的活动 CMD 仍保留原变量。非法 profile 被拒绝，缺失的 Claude 文件显示启动失败且未写成功记录。未使用真实 CLI 或密钥。
- 工作台：真实临时 Git 仓库，测试展开子目录、二进制提示、未暂存 Diff、未跟踪文件的中日文预览、项目切换。向下分屏两侧分别写出标记，验证焦点和进程状态；拖动左右分隔线核对保存宽度，缩窄窗口验证终端与工具栏仍可见。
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
- 从正式 ZIP 解压后启动真实窗口，用定向窗口消息驱动，检查截图、临时文件、退出码和配置。覆盖切换中英文及浅色、窄窗口、错误路径、损坏配置不覆盖、查找命中及未命中、退出查找后继续输入、会话退出及原位重开、退出确认。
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
