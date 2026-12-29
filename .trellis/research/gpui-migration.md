# CLI-Manager → CLI-Manager（GPUI）：哪些边界值得复用？

## 当前结论

**2026-12-24 · SSH 范围调整**：此前截图清单里的 SSH 主机与连接属于历史实现，当前 GPUI 边界以[终端跨层约定](../spec/backend/terminal-contracts.md)为准。

**2026-12-21 · 产品命名（用户纠正）**：GPUI 版本仍是 **CLI-Manager**，不是 FarDock。旧版与 GPUI 版应分别称为“旧版 CLI-Manager”和“GPUI 版 CLI-Manager”；导入、升级和界面提示不得使用 FarDock 作为产品名。

**2026-12-26 · 上游合并范围（用户确认）**：上游分支移除设置中的 MCP 与 Skills 管理、项目扩展入口及相关统计属于允许范围；合并时保留旧工作区 `extensions` 字段的兼容解析，但不保留这两块当前管理界面。供应商、代理和插件系统不因该删除而移除。已按上游 `8c05431` 合入；旧字段只读兼容，不恢复管理入口，不操作用户已投放的文件。主程序仅检查 `GAMPA228/FarDock` 正式版，插件使用独立签名目录，内核由插件管理。

**2026-12-17 · TEMP / 应用标识（用户纠正）**：GPUI 分支的名称、Logo、内置图标和可执行文件名均要对齐 `master`，不能只改窗口文案。`ef10c4a7` 的 `src-tauri/tauri.conf.json` 产品名为 `CLI-Manager`，`src-tauri/Cargo.toml` 和 `scripts/package-portable.ps1` 对应 `cli-manager.exe`。默认图标是 `f845583b` 引入的 V7 纯符号；标题栏 PNG 和 EXE 图标分别取自 `WindowTitleBar.tsx` 与 Tauri 打包配置。GPUI 的[内嵌资源](../../assets/README.md)不依赖 Tauri。保留工作区、安装身份和原生 Hook 配置文件名；已写入的旧程序绝对路径不自动改写，见[切换版本](../../README.md)。

**2026-12-16 · TEMP / 历史会话（HistoryWorkspace）**：用户补图确认，项目右键「会话历史」进入工作台，不是设置页或启动记录。对照 CLI-Manager 的 `useSidebarController`、`TerminalTabsView`、`HistoryWorkspace`、`HistoryListPane`、`SessionDetailPane`、`HistorySourceSettingsPage`，以及 7171b51c、844dd83e、8898d6e0、169190a6、3a32e9fb。项目 ID 负责定位目标及续聊绑定；读取按工作目录与 CLI 过滤，同目录不同配置可以看到同一份记录。原版「打开文件」未传 `open_file`，Windows 实际在资源管理器中选中文件。

FarDock [工作台](../../src/session_history.rs)用独立 `Page::Sessions`，保留原终端；`Section::Sessions` 管本机来源、命名和还原，`Page::History` 仍是启动记录。原版 HistoryWorkspace.tsx 单删与批删均确认，Codex 仅沿明确子代理父链向下删除。参照 historyStore.ts 与 catalog.rs 区分重新进入、后台刷新和强制刷新；FarDock 用 10 秒内存复用与加密元数据缓存，不依赖原版 SQLite 目录。索引不是续聊或删除授权。Claude / Codex 与另外十种只读来源的边界见[清单](../../docs/功能清单.md)和[实测](../../verification.md)。

**2026-12-16 · 用户补图：终端回滚、标签详情与文件右键（TEMP）**。对照 CLI-Manager 的 37cc08a3、TerminalTabHoverCard、useTerminalTabHoverCard 和 terminalTabsModel：[回滚](../../src/surface/scrollbar.rs)要用可命中的轨道与跨边界释放，不能只绘制偏移；在分屏中用非焦点窗格测试，不能把拖动转成文字选择。[悬停卡](../../src/terminal_tabs/hover.rs)需要允许从标签移入卡片，复制完整值，不复制缩略文字；手动关联历史只供阅读。

FileExplorerSidebar、PathCopyMenu 与 7acd79f4、c1163a2d、1b39e584：区分右键行、批选集与空白根，菜单不能被文件视口裁掉。「忽略」只影响显示，不写 .gitignore。FarDock 的[批量操作](../../src/files/transfer.rs)目前限本地同项目、拒绝覆盖、仅请求回收，不等同于原版的系统文件剪贴板与覆盖流程。[验证边界](../../verification.md)。

**2026-12-16 · 终端工作区（TEMP）**：对照 CLI-Manager 的 PaneTabBar、SortableTerminalTabs、WorkspaceLayoutMenu、useTerminalTabsController、useTerminalInput、terminalClipboardRead、clipboard_image 及 0e29c79f、f81d31be。布局入口在标题栏，右上角眼睛是回答预览，不是天气开关。GPUI Windows 的 CF_DIB 已转为 BMP，单取 `ClipboardItem::text()` 会丢截图。Codex 0.178.0 在 ConPTY 下对初始化时间、引号和连续输入敏感，不能用普通 Shell 的路径拼接代替多附件。实测范围和保留差异见[验收](../../verification.md)，行为约束见[终端约定](../spec/backend/terminal-contracts.md)。

**2026-12-16 · 原生供应商配置**：CLI-Manager 的 `service/runtime.rs::materialize_codex_profile` 复用 `service/global/materialize.rs::materialize_codex_config`；9115a5e5 与 ffa4989f 区分来源设置和目标 Home 的本地状态。旧 FarDock 将原生文档缩成模型选项，再按 Windows 命令行规则拒绝整份文档，合法的 MCP 工具表甚至无法保存。当前按[启动约定](../spec/backend/terminal-contracts.md)区分源文档、合并结果和运行配置；不使用真实全局配置作为写入目标。见[验证](../../verification.md)。

**2026-12-17 · Codex 审核记录**：CLI-Manager 的 `e6c1632e`、`ca649e5b` 通过 `scope.rs` 的稳定名称和 `codex_profile.rs` 的同名文件更新保留审核决定。FarDock 1.3.9 的随机 profile 即使已解除写锁，也会在新进程丢失决定。修复边界见[启动约定](../spec/backend/terminal-contracts.md)。

**2026-12-15 · TEMP / 状态栏与 Hook 复核**：对照原版 StatuslineSettingsPage、AgyStatuslineEditor、statusline/agy、HookSettingsPage、hooks/settings 和 hook-schema。状态栏有三种目标；[用户级应用](../../src/settings/native/config.rs)与启动覆盖分离，目标是本机或所选 WSL。六种 Hook 的接收开关不是安装状态；新增四种只跟随 FarDock 直启的任务，不能据此推断可读取子代理转录或外部事件。[实测及差异](../../verification.md)。

**2026-12-15 · TEMP / 工作区与集成**：对照 CLI-Manager `local-master` befe1c59 的 HookSettingsPage、StatuslineSettingsPage、CodexStatuslineEditor、SidebarSettingsPage、TerminalStatusBarSettingsPage、settingsStore 和提交 05592075、15cdd4dc、723fe38b、7171b51c、6106b0cb。原版有本地差异，未控制原版窗口。以下为本轮增量，[实窗与边界](../../verification.md)优先于旧版本清单。

- [任务事件和子代理](../../src/subagents/bridge.rs)按工具和新标签隔离。开关、文件检查、CLI 实际执行、提醒偏好是四个独立状态。安装/移除不由开关隐式触发。事件记录与会话正文分离。
- [原生状态栏](../../src/settings/statusline.rs)保留临时主题预览，不永久写入 CLI；[终端信息栏](../../src/settings/info_settings.rs)按字段 ID 保留偏好，AI 左对齐、系统右对齐，排序重置不改变可见性。今日费用来自所选本机历史，不是标签累计或实收。
- [侧栏](../../src/settings/sidebar.rs)分组记忆折叠与排序。双开时皮肤明暗独立于应用主题，Git 变更与图标按所在面板背景取色。仅支持统计与 Git 同时显示，统计和资源共用面板位置但由独立入口切换。原版 SidebarSettingsPage 的工具栏是开关网格，不是卡片排序列表；settingsStore 默认关闭时间轴、系统资源入口和 CPU 猫；GPUI 版已按用户要求于 2026-12-25 取消时间轴。app_memory.rs 的 WebView2 处理不适用于原生 GPUI；Windows 修剪当前进程，并清理失去父进程的本应用辅助进程（见 [app_memory.rs](../../src/platform/app_memory.rs)）。


**2026-12-15 · TEMP / 界面区域职责**：对照原版 NativeProviderSettingsPage、SettingsModal、SidebarFooter、TerminalStatusBar、useTerminalStatusBarData 和提交 91012b69、6106b0cb。全局目录管理供应商，不显示项目目标；设置关闭走统一的离开检查。工作台将[侧栏工具](../../src/tree.rs)与[终端信息](../../src/settings/status_bar.rs)分开。应用内存取物理工作集，网络和磁盘速率在 Windows 计数器采集到两个样本后展示；今日 Token 仅取手选本机历史。备份只表示已选本地目录。2026-12-16 复核 SidebarFooter、focus-controls.css、animations.css 和提交 4499bae9 后，[Hook 灯](../../src/tree/hook_light.rs)改按已启用桥接的本机配置显示灰、黄、绿，三色都使用 1.8 秒呼吸周期。灯不是通知开关，不推断 CLI 信任状态；点击进入设置，不直接重装。[实测与兼容](../../verification.md)

**2026-12-15 · TEMP / 供应商与扩展复核**（[验证与回退](../../verification.md)）：只读对照 CLI-Manager `local-master` befe1c59 的组件、写回链路与 15cdd4dc、9b933639、f71f4974、38b2c468，原版工作区有本地差异。未操作用户的原版窗口。下方早期清单不是最新状态。

- **供应商**：NativeProviderCard、NativeProviderCommonConfigSection 及 NativeProviderSettingsPage。原 FarDock 已有行内开关；[卡片](../../src/providers/card.rs)补厂商标志、状态解释和悬停菜单，显示继承和映射后的请求模型。就绪、工作区默认、实际启动快照不能混为一谈。
- **2026-12-29 · 1.5.12 通用配置（CommonConfig）**：对照 NativeProviderCommonConfigSection、useNativeProviderCommonConfig 和 NativeProviderCodeEditor，[通用配置](../../src/providers/common.rs)已用目录内原生多行编辑替代早期转义输入。焦点、展开和草稿分开管理；校验不写回，写队列确认后才标记已保存。用户确认本轮只修编辑与展示，不恢复旧数据；刷新从当前工作区已保存值重建草稿，不把旧版 Hook、审核记录、项目授权或 CLI Home 当成配置来源。[验证](../../verification.md)
- **MCP**：GlobalMcpPanel、NativeMcpPanel、mcpSaving.tsx 与 src-tauri 的 extensions/native.rs。按[选择和确认](../../src/extensions/controls.rs)分离本地意图、最后托管定义与当前原件。只读预览通过同一冲突检查单独生成选中片段，不暴露原件或授予写权限；[写回](../../src/extensions/native.rs)逐 CLI 核对。同一 Home 的 Claude 默认配置和显式环境变量有不同文件位置。Codex 采用 toml_edit 保留无关表和注释。
- **Skills**：GlobalSkillsPanel、ExtensionCliToggle、ExtensionCompactRow、ExtensionSortableList。两表按[过滤后仍可见的槽位排序](../../src/extensions/order.rs)。[来源与安装结果](../../src/extensions/records.rs)按引用和真实目标记录，区分本地引用、复制成功、文件一致、冲突与 CLI 实际加载；不推测旧来源，不做卸载、恢复或链接。仅本机 Claude Code / Codex，不覆盖 Grok 与原版全部管理能力。

**2026-12-15 · TEMP / AI 与扩展**：本轮只对照原版 CLI-Manager 源码及提交，未操作原版实窗。开发版见[隔离验收](../../verification.md)。以下为当前增量，表中旧版本缺口保留作历史参照。

- **供应商**：对照 NativeProviderSettingsPage、NativeProviderCard、NativeProviderFormModal、NativeClaudeConfigSection、providerModelCandidates.ts 和 15cdd4dc、d9abb028、040c2c14、b63acd59。复制按原版 repository/catalog.rs、support.rs 另分 ID，不复制密钥和绑定；已获取的模型候选不与本地推断混排。Claude 角色进入有效配置，Codex 不将公共模型固化到每个表单。见[目录](../../src/providers.rs)、[模型配置](../../src/provider/config.rs)和[启动约定](../spec/backend/terminal-contracts.md)。
- **CLI Home 与路由**：NativeProviderHomeSection 使用父目录解析，NativeProviderRoutingSection 依赖守护进程。FarDock [Home](../../src/providers/home.rs)支持本机和 WSL 发行版内目录，按工具检查元数据，选择历史来源是独立动作。没有 Grok 供应商、WSL 全局写入或请求整流。
- **按会话中转（1.5.12）**：参照 NativeProviderFailoverSection、routing.rs 和 route_http/forwarding.rs，但不照搬常驻守护进程或改写全局路由。项目指定优先于工作区默认；只有选中队首的本机托管 CLI 在新启动时捕获[已确认的队列](../../src/provider/relay.rs)。每终端使用独立地址、令牌和熔断状态；仅上游连接失败和指定 HTTP 状态允许换供应商，不能在流已开始后重放。见[转发](../../src/provider/relay/server.rs)、[实际请求构造](../../src/provider/relay/upstream.rs)及[Windows 原生 CLI 验证](../../verification.md)。不代表具备下文原版完整的全局接管、多密钥轮换或跨进程热切换。
- **供应商导入和全局应用（1.5.12）**：对照 NativeProviderImportSection、NativeProviderGlobalSection 和原版 providers/service/{import,global}。从 [cc-switch.db 选择导入](../../src/provider/cc_import.rs)是工作区增量，不替换同名项，不自动修复旧项目绑定。仅本机 Codex / Claude Code 支持[显式全局操作](../../src/provider/global.rs)；[目录标识](../../src/providers/access.rs)来自 Home 文件的唯一匹配，不等于工作区默认或运行中进程。仅选择 Home、项目启动和预览均不触发全局应用。详见[功能边界](../../docs/功能清单.md)及[验证](../../verification.md)。
- **扩展**：对照原版 features/extensions、SettingsModal 与 9b933639、b1616c2c，[清单](../../src/extensions/catalog.rs)与[项目投放](../../src/extensions/project.rs)按项目、定义和路径复核。对照 GithubSkillDialog、github.rs、d9e04ace，[GitHub 安装](../../src/extensions/github.rs)将入库和 CLI 复制分开报告；按固定提交拉取并校验所选 Git blob，不解压整仓。状态只代表最后一次磁盘检查，不判断 CLI 加载情况；不做链接同步、HTTP/密钥型 MCP 或卸载。
- **模型价格**：对照 ModelPricingSettingsPage、modelPricingStore.ts、model_pricing.rs 与 af5a5643、6d62a024、b285b4e0、15cdd4dc。见[开发版验收](../../verification.md)。[列表](../../src/pricing/list.rs)将已存价、缺价和候选分开；[工具栏](../../src/pricing/toolbar.rs)区分不受搜索影响的全部缺价、当前筛选和行内目标。首次初始化空表使用 [36 条参考价](../../src/pricing/reference.rs)，之后尊重清空结果。
- **报价合并**：[联网同步](../../src/pricing/sync.rs)并行读取 LiteLLM/OpenRouter，独立缓存两分钟，不持久化远程快照。未提供的分项不能当作明确报价 0；按目标模型补旧价、无旧价才补 0，不能修改共享快照。单条与批量共用预览值，精确命中也需确认。完整名称无命中时，按连续词元识别中转前后缀内的模型；不像原版那样用编辑距离推荐同系列的其他型号，因为批量确认会默认选中首个候选。确认后保存报价平台、源 ID、获取时间和缺项标识，不反推旧记录。手动改价标记为手动。
- **费用使用范围**：参考 historyRequests.ts、useTerminalStatusBarData.ts 和 TerminalStatusBar.tsx。[模型识别](../../src/session_history/report.rs)读取手选历史来源，按修改时间合并，在资源上限内不设时间窗，不再复用 80 条历史列表。[候选](../../src/pricing/catalog.rs)中的别名、版本归一不作为计费键；历史与[终端信息栏](../../src/settings/integration.rs)只取完整模型 ID 的本地价。[主会话估算](../../src/subagents/estimate.rs)只跟随已绑定并复核的本机主记录，不由 cwd 猜测归属，不含子会话，不等同于原版全局今日费用或实际账单。

**2026-12-15 · TEMP / 子代理**：[开发版验收](../../verification.md)。原版 CLI-Manager 的这条链是观察主 CLI 派发的子会话，而不是让应用自己请求模型。以下实现限本机 Codex / Claude Code，并非所有工具等价。

- **不是启动事件即分屏**：原版 `terminalRuntime.ts`、`subagentTranscriptModel.ts`、`terminalStatus.ts` 和 2017a365 用待定窗格避免空白分屏。FarDock [事件接收](../../src/subagents/bridge.rs) → [按主标签串行发现和复核](../../src/subagents.rs) → [独立只读视图](../../src/subagents/view.rs)。只收到启动事件或未写完一行都不挪走终端空间。待定窗口 60 秒；真实消息出现才自动展开，全部结束后按 Hook 弹框设置收起（本轮改为默认 60 秒，可关闭），点击阅读不自动收。多任务合用一个可切换的子窗，而非每个任务单独挤占一个 PTY 分屏。
- **归属与可读性**：参考原版 `src-tauri/src/features/terminal/subagent_transcript.rs`、`shared/lib/subagentTranscriptMessages.ts`、`SubagentConversation.tsx`、`historySubagents.ts` 与 65691452、deb00765、169190a6。按首行身份、父链、cwd、Codex 的轮次和通信双方识别归属；Claude 依赖父记录和专属子目录。继承的元数据不能覆盖子会话身份，加密块不解密；[转录](../../src/subagents/parse.rs)和[对话](../../src/subagents/conversation.rs)将执行项分组，保留上滚位置，底部才跟随输出。明确父链的 Codex 历史归组但仍参与原用量统计。
- **接入边界**：原版 `HookSettingsPage.tsx`、`settingsStore.ts` 默认开启子代理分屏，原生 hooks/settings 另有安装、特性与信任管理。FarDock [显式配置](../../src/subagents/setup.rs)子代理组只处理选定原生目录内、当前 EXE 的 SessionStart / SubagentStart / SubagentStop，读状态不自动修复。不代替用户授信，不迁移 CLI-Manager 注册项。无 Hook 可以手动关联。未覆盖仅父转录回退、Agent 工具事件、额外 CLI、SSH、独立多子窗、完整 Markdown、子任务控制或删除。


**2026-12-15 · TEMP / 基础偏好**：原版只读，按调用和提交核对；见[验证范围](../../verification.md)。未打包，工作区 v8 与正式版 v7 分开。以下增量优先于历史表格。

- **通用**：对照 DataStorageSection 与 PerformanceSettingsSection，接入[异步本地用量](../../src/settings/general/storage.rs)、低内存实际回滚提示。只统计配置和同目录原名备份，不做迁移、右键注册、删除数据或隐藏 WebGL 资源回收。
- **终端**：参考 e2ce03c2、terminalShellProfiles.ts、ThemeSettingsPage 和后端 shell.rs。用[稳定 ID](../../src/model/shells.rs)关联默认值和项目；[扫描与添加](../../src/settings/terminal/shells.rs)不会执行程序或重置禁用项。[启动](../../src/terminal/launcher.rs)再次检查，禁用只限制新建和重开。不同于原版，不支持自定义任意参数或 573ad8d6 的项目批改，暂未覆盖图片背景、角色色、后台保活和进程恢复。
- **快捷键**：对照 7698b254、useKeyboardShortcuts 和 aiPathFormatter。侧键在松开时切换，新增第 21 项 Alt+P 只复制文件树/只读预览的相对路径，不是复制会话正文或自动发送。原有绑定优先。
- **命令模板**：对照 2490fc71 和 `master@ef10c4a7` 的 `CommandTemplatePanel.handleRun`；全局空模板仅作占位，描述不进入命令。2026-12-17 用户纠正：右上打开快速执行面板，设置页「填入」仍不发回车。见[输入约定](../spec/backend/terminal-contracts.md)。

**2026-12-14 · FarDock v1.3.5**：按用户指定模块复核基础偏好四页、空态及右栏。对照原版源码、提交和截图，在隔离工作区检查设置如何影响真实操作和已有会话。最容易漏掉的是首次安装与旧偏好分开处理、换肤时的文字对比、输入优先级、作用域与进程生命周期。见[本轮范围](#截图逐项复核)、[验收](../../verification.md)。

**2026-12-14 · FarDock v1.3.4**：同一份本地历史接入原生 CLI 续聊和费用估算。对照原仓库 `historyResumeCommand.ts`、`historyResumeProject.ts` 和历史用量 `usage.rs` 的职责，在 FarDock 分别验证所选项目、[启动参数](../../src/session_history/resume.rs)和[本地计数](../../src/session_history/usage.rs)。不复用原仓库的数据库、进程服务或账号。文件、Git 和项目扩展以实测磁盘结果验收。

**2026-12-14 · FarDock v1.3.3**：本轮把供应商选择延伸到新进程和模型发现，项目扩展、文件与 Git 操作核对到磁盘或索引。按下表区分当前覆盖和历史缺口，未宣称全量还原。

**2026-12-14 · FarDock v1.3.2**：五组 17 个桌面入口均已接入，入口数量不代表完整度。原始差距和新一轮逐图范围见[复核](#截图逐项复核)，未移植旧仓库源码、数据或后台服务。

**2026-12-14 · 设置与截图覆盖（历史）**：1.3.1 的功能清单只列可用能力，不代表已经还原全部原型。见[截图逐项复核](#截图逐项复核)。

**2026-12-14 · FarDock v1.3.1**：按下方[业务复核](#供应商业务复核)拆开供应商目录、项目绑定与[启动快照](../../src/provider/launch.rs)。新增不再要求事先创建 profile 或 settings；v4 引用保留原义。预览与新会话用同一份[生效配置](../../src/provider/config.rs)，映射在直连启动时选定模型，不是中途转发。原版项目树 `TreeNodeItem.tsx`、`projectStore.ts` 的提示方式见[界面约定](../spec/frontend/index.md)。[实测](../../verification.md)覆盖两个原生协议的本地请求；未实现全局应用、跨协议转换或工作树覆盖。

**2026-12-14 · FarDock v1.3.0**：依据用户的终端和 Git 截图调整[交互约定](../spec/frontend/index.md)。v3 用单个 tool 表示 Shell 或 CLI；[v4](../../src/model.rs) 按类型保留旧选择，[表单](../../src/editor/form.rs)分开配置。工作区变更和提交详情复用[目录树](../../src/git/tree.rs)，[日志](../../src/git/history.rs)按项目、引用和请求身份接收结果；增删行数按完整相对路径匹配，不按输出行号配对。设置里的本地引用、模板及清单不是远程账号、CLI 全局配置或安装服务。见[功能边界](../../docs/功能清单.md)。

**2026-12-14 · FarDock v1.2.0**：1.1 由分组路径推导目录，无法保留空目录或同级顺序。改用[独立目录和稳定 ID](../../src/model/tree.rs)，[拖放](../../src/tree/drag.rs)只改变工作区元数据。窗口改为[主题标题栏](../../src/titlebar.rs)，系统按钮交给 Windows 命中处理。供应商[设置目录和详情](../../src/providers.rs)与右栏使用同一绑定逻辑，只预览传给新进程的参数，不读取配置正文。交互对照要求见 [GPUI 界面](../spec/frontend/index.md)，迁移、回退见 [README](../../README.md#本地数据与卸载)。

**2026-12-14 · FarDock v1.1.0**：按交互独立实现了 [项目菜单](../../src/projects.rs)、[供应商引用](../../src/providers.rs)、[三栏工作台](../../src/dock.rs)、[文件预览](../../src/files.rs)、[只读 Git](../../src/git.rs) 和 [设置分组](../../src/settings.rs)。项目配置、布局和历史关联稳定 ID。供应商只传递本地配置引用，实际参数经隔离替身验证，不表示验证了真实账号或全局热切换。升级与回退见 [本地数据](../../README.md#本地数据与卸载)。未复用旧仓库源码或新增产品依赖。

**2026-12-14 · FarDock v1.0.0**：首版用单个 Rust 包、GPUI 0.3.0 原生视图和 `alacritty_terminal` 0.26 的 Windows ConPTY 事件循环。每个会话拥有独立终端；标签与分屏按 ID 选择，不因重绘或切换重启 PTY。终端线程消费字节、容量 1 的通道仅合并重绘通知。没有接入旧 daemon、WebSocket、xterm 快照或 SQLite。重开是启动新进程，不是恢复历史会话。见 [功能边界](../../docs/功能清单.md) 和 [实测](../../verification.md)。

**工具链条件**：本机 Rust 1.97 编译 GPUI 依赖时报 `trim_prefix` 不稳定；仓库固定 1.100.1 后构建通过。此结果并非最低支持版本判定，不要求更改全局默认工具链。

**当前范围（2026-12-14 用户确认，2026-12-24 调整）**：本阶段专注原生桌面端，不内置浏览器、桌宠或 Web 端（Web/Tap）。不为这些功能引入 WebView2 等依赖或预留空模块。用户要求用桌宠试用插件流程：[桌面宠物 · Mikan](../../examples/plugins/desktop-pet/README.md) 是独立 Windows x64 原生插件，普通版可以通过开发者模式本地试装未签名包，未上架，不随主程序构建或安装。

**本地插件边界（2026-12-23 用户确认）**：已批准先做插件计划第一、二轮，即本地插件协议与管理、原生进程及 IPC。安装、启用、运行是三个独立状态。不为插件引入 WebView，不自动启动原生程序。随后用户同意第三、四轮：宿主菜单、命令、设置与状态栏，独立市场前端的探索、详情、已安装及更新管理。第五至七轮用户确认：在个人仓库 `GAMPA228/FarDock` 内使用独立插件目录和插件专用 Releases，开发 GitHub 在线目录、审核签名发布流程及独立 SDK；市场访问 GitHub 要支持代理。Actions 只在个人仓库运行。本次只做本地实现与验证，不代表已部署、配置正式密钥或授权推送发布。协议和验收边界见[本地插件](../../docs/本地插件.md)。

**桌宠资源（2026-12-24 用户确认，已实现于插件 0.2.0）**：默认小橘，适配 Codex 网站 ZIP、pet.json 与 WebP 图集 V1/V2，外部 Codex 和原版已导入的 Codex 宠物目录只读。用户明确不适配原版 .clipet。插件包与宠物资源分开，切换宠物不换宿主。可选状态联动走通用 `agentActivity` 请求，默认关闭。见[插件说明](../../examples/plugins/desktop-pet/README.md)、[验证记录](../../verification.md)。

**插件交互验收（2026-12-24 用户反馈，待改进）**：后续插件注意弹层与宿主主题、语言和焦点行为的一致性，实测点外部空白关闭、切换窗口及返回终端。涉及 Hook 跟随时，要在实际发行宿主上验证真实事件到插件表现，不能只验收模拟状态或开发构建。桌宠 0.2.0 的系统菜单和旧安装版缺少 `agentActivity` 是反例；具体改造方案未定。

**插件平台分轮范围（2026-12-24 用户确认）**：首两轮协议、能力协商、版本兼容与授权、主题、语言、设计变量与宿主图标后，用户确认继续第三至六轮：通用菜单浮层、声明式设置布局、Hook 事件中心及通用扩展服务和开发规范。保留已有 v1 插件，用独立示例验证；不继续开发桌宠。此处仅记录范围，进度见[验证记录](../../verification.md)。见[本地插件](../../docs/本地插件.md)和[SDK](../../plugin-sdk/README.md)。

**插件信任（2026-12-24 用户确认，已在本地实现）**：参照 DBX 区分官方市场与本地安装。市场目录和包只认构建时官方公钥，本地文件与目录可手动管理受信作者公钥。开发者模式默认关闭，仅允许额外安装未签名原生包；坏签名或未信任签名不降级。撤销后停止并禁用相关插件。普通版联调插件不应再要求重编宿主。见[本地插件](../../docs/本地插件.md#开发者与信任)、`src/plugins/trust.rs` 与 `src/plugins/store/tests.rs`。

**插件入口（2026-12-24 用户确认，已在本地实现）**：设置中的「本地插件」改为「插件」，默认展示「已安装」，通过同页「插件市场」标签切换，不再跳转到独立市场页面。移除右栏拼图入口与市场独立侧栏，分类和本地安装使用下拉菜单，可更新作为筛选。此布局取代上一轮独立市场页设计。见[使用说明](../../docs/本地插件.md)。

## 截图逐项复核

### 1.5.4 开发版 · 主题与基础控件

`master@ef10c4a7` 的 `themes.css` 按特异性覆盖背景和交互色；`terminalThemes.ts` 单独解析自动终端配色。GPUI 沿用原有应用索引，24 个映射覆盖 19 套明确的终端色表；其余独立预设仍保留原有推导。原版 `useTerminalToolbarRenderer` 给工具栏设置 `terminalActionSidebarStyle`，`useTerminalTabsController` 按侧栏皮肤生成该样式。只有选择「跟随终端」时才应要求工具栏与终端同底色。见[阶段记录](../../docs/GPUI界面迁移与验收.md)。

**2026-12-17 · 终端快捷键**：对照原版 `useXTermController`、`useTerminalInput`、`terminalKeyRouting`、`CommandPalette`。Ctrl+C 的复制与中断是按当前终端选区做的分支，不是把“复制”重新绑定到 Ctrl+C。应用接管鼠标时需 Shift 拖出宿主选区；保留 Codex 的 Shift+左右。[路由](../../src/input/routing.rs)吞掉重复 Ctrl+C，[输入编辑](../../src/terminal/edit.rs)不把任意历史选区当作可编辑输入。当前支持 22 个可改动作。命令面板模板只填入，工作台快速执行面板另有显式运行按钮。

### 1.3.5 基础偏好、右侧工具栏与终端空态（历史）

用户补图按模块核对。原版实窗只截取正在运行的 CLI-Manager 右栏，不操作使用中的终端；原版空态、通用与导航对照用户截图，其他状态结合源码和提交核对。以下提交哈希均属参照仓库，不代表复用代码。其他图的进展及缺口沿用下方历次记录。

| 模块与原版依据 | FarDock 已接入与核对 | 差异与未覆盖 |
|---|---|---|
| 通用：GeneralSettingsPage、settingsStore、App.tsx、contrast.ts，0b36bb30、4b4108b6、7171b51c | [通用](../../src/settings/general.rs)浅深各 12 套、自动语言、系统跟随、精致图标、[字体与色板](../../src/settings/controls.rs)。对比低于 1.6 保留值但不应用，低于 4.5 提醒。统计入口、低内存与现有配置共用状态 | 只支持简中和英文。Windows 集成还涉及 open_terminal.rs 的请求投递和队列；未注册右键菜单、未做存储迁移。低内存限新终端回滚，并非原版全部内存优化 |
| 终端：ThemeSettingsPage、TerminalThemePresetGrid、TerminalAppearancePreview、terminalThemes、terminalShellProfiles，9d6b31e7、7abdc485 | [折叠状态与扫描](../../src/settings/terminal.rs)、[65 套预设与覆盖](../../src/settings/terminal/palette.rs)、[运行网格](../../src/surface.rs)。预览不执行命令；换皮肤保留原有 CMD 的未发送文本。检测可执行文件不启动 WSL | 颜色是独立实现，不承诺每个 ANSI 值相同。未做自定义/禁用 Shell、图片背景、TUI 角色色、独立 Markdown 配色、分屏标记、后台保活、跨项目混看和进程恢复 |
| 快捷键：ShortcutSettingsPage、useKeyboardShortcuts、terminalKeyRouting、terminalScrollShortcuts，3ba3d707、b7eb8008、1fbfaf08 | [动作与冲突](../../src/settings/shortcuts.rs)和[键盘分发](../../src/input.rs)共用映射。改绑后核对空态和实际新建；保留终端 Shift 方向键、分屏和备用屏优先级 | 可改 20 个动作，非全量命令；不含复制 AI 内容、鼠标侧键。只对直接启动的 AI 工具分派换行，不等于完整 Kitty 支持 |
| 命令模板：TemplateSettingsPage、templateStore、CommandTemplatePanel，2490fc71、21c50b0a | [双栏与下拉](../../src/templates/view.rs)、[作用域及填入](../../src/templates.rs)、[快速执行](../../src/templates/quick.rs)。全局和项目重启保留，会话模板在 CMD 退出后清除 | 全局空草稿不可执行；搜索、选择或设置填入不执行，右栏运行复核活动本地普通 Shell |
| 右侧栏、空态：SettingsIcons、terminalActionIcons、TerminalTabsView、terminal-empty-tabs.css，d9abb028、18d6b723 | [工作台工具栏](../../src/dock.rs)、[设置导航](../../src/settings.rs)、[空态](../../src/ui.rs)可切精致/经典。新配置按文件、统计、供应商、Git 排列，旧配置不重排。打开终端和热键共用新建逻辑 | 仅绘制已接入的动作，不用图片替代控件，不增加后台任务等空入口。用户已暂缓浏览器、桌宠和 Web/Tap |

### 1.3.4 进展与待办（历史）

按原图号继续核对，表中只描述现有桌面端覆盖，不将替身验证视为实际账号可用。[验收](../../verification.md) · [入口及限制](../../docs/功能清单.md)

| 图号 / 场景 | 已有操作和本轮变化 | 仍未覆盖 |
|---|---|---|
| 1–3、4 | 历史及右栏统计：按选定来源和项目范围统计四类 Token，查本地价格表、列出缺价并进入价格维护。保留手动试算和模板目标选择 | 账号额度、真实账单、远程报价、完整历史及跨设备汇总 |
| 5–7 | 保留新进程生效配置、同工具通用和专属预览 | CLI Home 全局写入与回滚、Grok、跨协议路由 |
| 8–11 | 延续 1.3.3 多密钥，续聊确认展示目标供应商，启动使用项目当前配置 | 自动轮换、故障转移、任意原生文档 |
| 12 | 选中项目 → 勾选 MCP → 核对缺项、相同、冲突 → 确认新建或备份后补缺 → 复查。未选项不删 | 任意配置格式、逐项停用/卸载和 CLI 加载状态 |
| 13–18 | 单个本地 Skill 预览与复制，两类目标独立复查 | 在线检索、包管理、增量更新、全局安装与卸载 |
| 19–23、右键补图 | 保留行内目录、终端下拉、SSH 与代理。项目菜单进入扩展或会话，续聊按目录和工具匹配后核对项目 ID | 终端编辑框内直接选择扩展、Worktree 覆盖、远程文件与独立参数历史 |
| 设置及右栏补图 | 支持本地 Codex / Claude 原生历史选择、确认新开标签及统计。区分启动记录、CLI 对话和终端回放 | 远端续聊、跨重启进程恢复、完整 16 字段、CLI Hook 插件、云同步、自动更新和任务托管 |
| 文件与 Git 补图 | 保留文件图标、变更与日志目录树。新增多行编辑、内存草稿、保存冲突检查；核对暂存后本地提交，成功打开日志 | 文件删除、监听、分块暂存、还原、签名与钩子、分支及工作树管理、拉取推送 |

浏览器、桌宠、Web/Tap 继续暂缓。以下表格为对应版本当时的差距。

### 1.3.3 历史增量与当时缺口

原版密钥交互参照 `NativeProviderDetailModal.tsx` 与 `NativeProviderKeySection.tsx`。FarDock 独立实现，不显示已保存的密钥明文，采用[项目启动约定](../spec/backend/terminal-contracts.md)。[本版本验收](../../verification.md) · [功能清单](../../docs/功能清单.md)

| 图号 / 场景 | 当前状态 | 仍未覆盖 |
|---|---|---|
| 1–3、4 | 延续 1.3.2：手动试算、模板选择项目和同项目 Shell | 账号额度、自动费用、远程报价与会话恢复 |
| 5–7 | 设置 → 供应商 → 详情 → 配置预览：同工具通用、专属文档、生效结果三层；受管值只取表单，引用仅显示参数 | CLI Home 全局预览、写入与回滚，Grok 与跨协议路由 |
| 8–11 | API 密钥按供应商新增、修改、启停、手动切换、移动和确认删除；删除当前项要选替代。回环获取模型和本机新进程分别验证 | 自动轮换、故障转移、任意原生文档与协议转换 |
| 12 | 本地清单之外，预览并确认新建 Claude 项目 `.mcp.json`，复查文件是否一致 | 已有文档合并、逐项启停和 CLI 实际加载状态 |
| 13–18 | 本地单个 Skill 预览文件列表、确认、项目复制并复查；不下载或执行 | GitHub、包管理、增量更新、全局安装或卸载 |
| 19–23、右键补图 | 保留目录、终端下拉、SSH 与代理；新增项目扩展，右击目标与工作台选择分开，支持在设置下拉改目标 | 原终端编辑框内扩展控制、Worktree 覆盖、远程文件与独立参数历史 |
| 设置及右栏补图 | 保留 1.3.2 的入口，未将只读会话算作续聊 | 续聊、完整 16 字段、CLI Hook 插件、云同步、自动更新和任务托管 |
| 文件与 Git 补图 | 保留目录图标与日志右侧提交树，文件树支持搜索、新建、改名；Git 单文件暂存及取消，确认前核对目标 | 文件正文编辑、删除、自动监听、分块暂存、还原、提交和推送 |

### 1.3.2 历史增量与当时缺口

按下表追踪原 23 张与补图，1.3.1 的原始缺口保留在后面。[功能入口](../../docs/功能清单.md) · [验证与限制](../../verification.md)。桌宠、浏览器、Web/Tap 继续暂缓，远程连接页不以 SSH 冒充。

| 图号 / 场景 | 本次接入 | 仍未覆盖 |
|---|---|---|
| 1–3 | 账号、额度卡片不计入已交付；新增独立模型价格维护、未定价发现和手动试算 | 真实账号额度、自动费用归集与远程报价同步 |
| 4 | 指定任意项目模板、同项目目标 Shell、预览与回读 | 不持久绑定进程，不恢复旧会话 |
| 5–7 | 目录独立编辑通用配置，校验后用于启用通用配置的供应商；启停与项目绑定互锁 | CLI Home 全局预览、应用和回滚，路由、Grok 供应商、分层对照 |
| 8–11 | 原有单密钥和受限文档仍可使用 | 未补多密钥列表、轮换、任意原生文档或协议转换 |
| 12 | MCP 本地新增、编辑、校验、预览、保存和导出 | 未安装到 CLI，不管理各项目真实启用状态 |
| 13–18 | 保留既有本地 Skills 清单、扫描、刷新 | GitHub 安装、包管理和目标投放未做 |
| 19–23 | 默认本地或 SSH、项目代理、同工具参数建议；保留 CLI/Shell 下拉与新建目录 | 不额外存已删除的历史参数，未做远程文件、Worktree 配置、项目 MCP/Skills |
| 设置、右栏、项目菜单补图 | 快捷键改绑、字体、配色、面板排序、历史预览、全屏、实时资源、备份、诊断、本地事件、Codex 状态行和终端信息栏 | 没有 WebDAV、自动更新、跨重启回放、续聊、CLI Hook 安装、全部 16 项统计字段、天气、任务托管 |
| Git 与文件树补图 | 右侧目录独立箭头与类型图标、文件分类图标、Git 目录聚合和徽标。保留 Git 日志右侧提交树 | 文件与 Git 写操作、自动监听未做 |

### 1.3.1 复核基线

**2026-12-14 · CLI-Manager `befe1c59` 本地源码与用户截图，对照 FarDock 1.3.1**。[现有功能](../../docs/功能清单.md) · [已执行测试](../../verification.md)。此次只核对，不把发现的缺口算作交付。

### 19 个设置入口

按截图顺序，原版 5 组 19 项，FarDock 4 组 8 项。去掉明确暂缓的桌面宠物后，18 项中 **7 项同名但只实现一部分、1 项仅有相关操作、10 项没有对应页**。这 10 项里「远程连接」是 Web 服务相关，需单列；即使排除它，仍有 **9 项明确缺失**。不能从入口数推算功能完成率。

证据：原版 `src/features/settings/api/SettingsModal.tsx` 的 `SETTINGS_TAB_ORDER`、分组和渲染分支；赞助开关为关，命令建议不在该导航序列。下表英文为原版 `components/pages/*SettingsPage.tsx` 文件名前缀，Hook 在上一级目录。FarDock 对照 [Section 与实际渲染](../../src/settings.rs)、[持久化](../../src/model.rs)和[工作台](../../src/ui.rs)，逐个点开便携版全部 8 页核对。表中缺口不是仅看截图推断的开发承诺。

| 组别 | 原版入口及源码 | 1.3.1 | 实际差距 / 后续验收点 |
|---|---|---|---|
| 基础偏好 | 通用 General | 部分 | 双语和深浅色可用；没有主题预设与强调色、界面字体、存储和性能设置。 |
| 基础偏好 | 终端 Theme | 部分 | 仅默认 Shell、字号；缺字体、配色、背景、标签与关闭行为。终端始终深色。 |
| 基础偏好 | 快捷键 Shortcut | 部分 | 只能看固定按键表，不能搜索、录制、更改、检测冲突和恢复默认。应验证真正的按键分发。 |
| 基础偏好 | 命令模板 Template | 部分 | [模板](../../src/templates.rs)支持全局和当前项目；缺指定其他项目和绑定会话的作用域。 |
| AI 与扩展 | 供应商 NativeProvider | 部分 | 能创建并给新会话使用，但只覆盖项目级 Codex / Claude 直连；图 5–11 仍有多个完整流程缺失，见下。 |
| AI 与扩展 | MCP 与 Skills | 部分 | [清单](../../src/extensions.rs)能导入、预览和扫描，不能按 CLI 或项目管理启用、安装和实际应用状态。 |
| AI 与扩展 | 模型价格 ModelPricing | 缺失 | 没有价格编辑、发现未定价模型、候选同步、确认应用和费用统计。 |
| 连接与数据 | 远程连接 RemoteConnections | Web 相关 | 原版两个模式是本机 Web 服务、连接远程服务器。依照暂缓 Web 的边界单列，未做；不是 SSH。 |
| 连接与数据 | SSH 主机 SshHosts | 缺失 | 没有主机分组、导入、主机选择与 SSH 项目启动；本机 Shell 下拉不等同于此。 |
| 连接与数据 | 代理配置 Proxy | 缺失 | 没有全局和按 CLI 的继承、直连、自定义与测试，项目表单也没有覆盖入口。 |
| 连接与数据 | 同步 Sync | 缺失 | 没有按数据域备份、导入导出、恢复预览及 WebDAV 同步。升级自动备份不是同步。 |
| 连接与数据 | 历史会话 HistorySource | 缺失 | 没有各 CLI 的来源、目录校验、历史内容与继续会话。50 条启动记录只是重开进程。 |
| 工作区与集成 | Hook | 缺失 | 没有按工具查看接入状态、配置事件通知和验证事件反馈。 |
| 工作区与集成 | 状态栏 Statusline | 缺失 | 原版按 CLI 配置状态行组件、配置档和预览；不是 FarDock 窗口底部的固定信息。 |
| 工作区与集成 | 侧边栏 Sidebar | 仅相关 | 「侧栏与记录」能重置宽度、查看启动记录。缺面板布局、皮肤、过滤、资源与统计卡片显隐排序。 |
| 工作区与集成 | 终端信息栏 TerminalStatusBar | 缺失 | 原版 16 个字段可显隐和排序，包含消耗、费用、AI 状态和系统资源。不是上一项 CLI 状态行。 |
| 工作区与集成 | 桌面宠物 DesktopPet | 已暂缓 | 用户明确暂不做。 |
| 系统 | 开发者 Developer | 缺失 | 没有诊断、调试、兼容性和会话恢复设置。原版 WebView 选项不应机械移植。 |
| 系统 | 关于 About | 部分 | 已接入应用概览、在线更新检查（个人仓库 GitHub 正式版、失败重试、Markdown 更新说明）、项目资源与作者信息；保持手动前往 Release 下载，未接内置下载与安装重启。 |

### 23 张图及补图

本轮对照会话内 8 批共 38 张附件，含重复帧和 FarDock 反例。下表按原批次和图号定位；重复帧合并记录，不代表忽略。只保留导航对照，不收录私人配置、账号或会话正文。

| 图号 | 已有行为 | 未覆盖的重点 |
|---|---|---|
| 23 张中 1–3 | 无对应界面 | 同一账号及额度卡片画面；不能只凭截图认定为旧桌面端的独立页面。与模型价格、用量统计分开，不计入 19 项。 |
| 4 | 模板左右栏、搜索、编辑、变量预览 | 作用域与会话绑定未齐。 |
| 5 | 可搜索、排序、配置与绑定 | 目录 / CLI Home / 路由三个顶层入口只做了目录。缺 Grok Build 供应商、导入、启停、全局当前标识和独立可展开的通用配置编辑。能启动 Grok CLI 不等于能配置其供应商。 |
| 6–7 | 基本信息、生成配置预览 | 项目绑定不能替代全局变更预览及应用；缺原版生效配置的分层对照。 |
| 8 | 表单支持一个加密密钥 | 缺独立 API 密钥列表、排序、启停、激活与替换流程。 |
| 9–11 | 受限的额外配置 | 缺完整配置文档的独立编辑、校验和保存；表单预览不能代替。 |
| 12 | MCP 清单导入、导出和预览 | 缺直接添加编辑、保存配置、目标选择、刷新并核实实际安装与启用状态。 |
| 13–18 | Skills 本地目录导入、扫描和刷新 | 缺 GitHub 安装、受管包、按目标安装及实际状态。 |
| 19–20 | 本地路径、项目分组、CLI、Shell、参数及环境变量 | 缺本地 / SSH 类型选择、启动参数历史下拉、代理、项目 Worktree 设置及项目 MCP 与 Skills。 |
| 21–23 | [CLI / Shell 下拉](../../src/editor/form.rs)和[行内建目录](../../src/tree.rs)已接入 | 仅确认这些入口，不代表所有 CLI、Shell 和自定义预设均已验证。 |
| 最初两批各 4 张 | [项目右键](../../src/projects.rs)、可拖目录、主题标题栏、[文件树](../../src/files.rs)及[右栏](../../src/dock.rs) | 项目菜单缺会话历史及项目扩展；文件只读。右侧缺模板快捷操作、沉浸全屏、回放、用量、资源、后台任务、天气和工具显隐排序。浏览器暂缓。 |
| Git 2 张与右侧树补图 1 张 | [右栏变更](../../src/git/changes.rs)、[三栏日志](../../src/git/history.rs)、提交详情目录树 | 仅只读，缺暂存、提交、拉取推送、分支及工作树操作。 |
| 新增供应商 2 张、小标签 1 张、设置导航 1 张 | 新增表单、项目小标签已接实际启动与绑定 | 只支持原生协议，未做上游转换、请求体覆盖；完整导航见上表。 |

交互差距以原版 `NativeProviderSettingsPage.tsx`、`NativeProviderDetailModal.tsx`、`ConfigModal.tsx`、`useTerminalToolbarRenderer.tsx` 和 `GitWorkspace.tsx` 等入口复核。原版全局应用和路由的区别见[供应商业务复核](#供应商业务复核)。

## 供应商业务复核

**2026-12-16 用户确认的验收要求（实现范围见[实测](../../verification.md)）**：对照 NativeProviderDetailModal 和 NativeProviderFormModal，使用原生多行编辑器，区分源文档、通用、供应商、生效与实时差异。表单生成内容不得覆盖手改，完整配置可按文档独立编辑。验收包括取消、保存、重开、切密钥及真实回环请求，不能只验 UI。

**2026-12-15 · TEMP / Codex**：原版前端 `nativeProviderAdvancedConfig.ts::generateCodexConfig` 的 `custom` 是新建模板，不是不可变的线程 ID。对照后端 `global/materialize.rs::materialize_codex_config` 的显式选择与单表推断、`runtime.rs::parse_runtime_config` 的选中表密钥变量和按供应商生成变量的回退。另一路 `scope.rs::codex_config_overrides` 采用固定的路由别名，不适合作为已有线程的恢复依据。FarDock [托管配置](../../src/provider/codex.rs)与[历史续聊](../../src/session_history/resume.rs)遵守[终端约定](../spec/backend/terminal-contracts.md)。原版模板的登录标志不能直接照搬到仅通过进程环境提供密钥的路径，见[原生 TUI 验证](../../verification.md)。

**2026-12-14 · Provider，CLI-Manager `befe1c59` 对照 FarDock v1.3.0**。用户指出「新增供应商」做错了。原版从供应商配置生成启动所需的 profile 或 settings；FarDock 反过来要求用户先有它们。**引用已有配置不能替代创建供应商。** 下述是原版行为和差距，不是 FarDock 已实现或必须照搬的存储方案。见[复现实测](../../verification.md#供应商业务复测)。

### 从新增到真正使用

原版前端路径相对 `src/features/`，服务路径相对 `src-tauri/src/features/providers/service/`。

| 用户操作 | 原版的状态变化、结果与边界 | 主要依据 |
|---|---|---|
| 新增或编辑 | 按 CLI 维护独立记录。名称必填；官网、分类、备注是目录信息。URL、模型和上游格式参与生成专属配置；手改文档后不再由表单自动重写。校验文档、映射和 JSON 覆盖项。Codex 的高级选项与 Claude 的分角色模型不是一套字段。 | `settings/components/providers/NativeProviderFormModal.tsx`、`nativeProviderAdvancedConfig.ts`、`repository/support.rs` |
| 获取模型 | 有地址和草稿密钥或可用的已激活密钥时可查询，新增时无需先保存。接口返回与已配置模型、价格表和同类供应商候选分开；换地址、换供应商、换 CLI 或重开表单后旧结果失效。 | `useNativeProviderModels.ts`、`providerModelCandidates.ts`、`models.rs` |
| 保存 | 先按 CLI 分配 ID、落库并追加排序。默认启用，不设为全局当前，不绑定项目。密钥可留空，此时进入详情；填写时另建首条并激活。第二步失败时刷新已建记录，转编辑同一 ID；重试不能重复创建。编辑时未变或留空不覆盖原密钥。 | `settings/components/pages/NativeProviderSettingsPage.tsx::handleSaveProvider`、`useNativeProviderCatalog.ts::createProvider`、`repository/catalog.rs` |
| 看生效配置 | 启用公共配置时，以公共配置为底、专属值优先。Claude 深合并 JSON；Codex、Grok 合并 TOML 表，数组及标量整体替换。详情对 Codex 模型做投影并脱敏。详情合并失败可回显原配置，但启动准备可能报错，能看不等于能启动。 | `repository/documents.rs`、`repository/catalog.rs::get_provider`、`scope.rs::effective_settings` |
| 右击项目或工作树 | 只给目标及对应 CLI 写供应商 ID 引用。禁用、配置无效或无激活密钥时不可选；重置只删除该层该 CLI 的覆盖。目录有 Grok Build 不代表此入口可切 Grok。全局当前或被项目、活动工作树引用的供应商禁止删除或禁用。 | `providers/api/ProviderSwitchModal.tsx`、`providerSwitching.ts`、`repository/catalog.rs` |
| 启动新终端 | 显式指定 → 所属活动工作树 → 项目 → 跟随全局。无覆盖时，查询可以显示全局当前，启动准备则直接返回空，CLI 自行读取默认配置。有覆盖时校验、合并、生成启动快照；本机 Codex 可生成专用 profile，Claude 使用 settings 文件。再结合项目扩展准备启动参数与环境，创建 PTY 失败释放快照。 | `scope.rs::{scope_override,prepare}`、`runtime.rs`、`terminal/lib/terminalLaunch.ts` |
| 右栏快捷切换 | 未接管时针对当前 CLI 配置目录预览、确认、校验是否已变化、备份并应用，有失败恢复路径。已接管且有路由状态时，手动模式更新单项队列，自动故障转移模式由队列控制，不允许点行绕过。与项目绑定是两种操作。 | `terminal/components/ProviderQuickSwitchPanel.tsx`、`useProviderQuickSwitch.ts`、`global.rs` |

**运行边界**：在原版 `src-tauri/src/infrastructure/daemon/route_http.rs` 与 `route_http/forwarding.rs` 能追到模型映射应用于转发请求。不能据此推断 CLI 直连也执行映射。自定义 User-Agent、Header、Body 已看到编辑和序列化，尚未证实实际请求应用了这些值；需分直连和本地路由验证。上游格式可选也不代表每种目标 CLI 都能直接使用。

### FarDock v1.3.0 的断点与复验建议（历史，非当前状态）

- [数据模型](../../src/model.rs)只存 ID、名称、工具与 target。[新增](../../src/editor.rs)校验引用格式，[详情](../../src/providers/details.rs)只预览参数，[启动器](../../src/terminal/launcher.rs)不会生成配置。建议旧 v4 引用作为「已有配置」保留，不猜测 URL、模型或凭据。
- [右键和右栏](../../src/providers.rs)都走当前项目绑定，打开右键入口先切当前项目。删除共享引用会清空所有关联项目的绑定。项目树和启动各自判断供应商，保存反馈也早于写盘结果。原版启动还会合并项目扩展，FarDock 的 MCP 与 Skills 目前只是本地清单。
- **当时建议的验收顺序**：从空配置创建 → 首条密钥失败后在原记录补配 → 对比公共与专属配置 → 绑定、重置及阻止误删 → 重启后用两个隔离测试端点核对实际目标和模型。覆盖同路径不同项目、工作树继承、旧会话不被重定向、写盘失败不报成功。全局应用与路由另验取消、过期预览、失败恢复及真实转发，不能用项目绑定测试替代。

## 桌面功能复用评估（2026-12-14，历史调研）

以 CLI-Manager 1.5.4 本地工作树（`befe1c59`，有未提交差异）为参照。下文 `src/` 和 `src-tauri/` 路径属于旧仓库，FarDock 源码用链接标识。此前的隔离试验仅验证技术可行性，不作为优先移植源码的依据。后续按用户澄清的 [重构原则](../spec/index.md#重构原则) 取舍。

**复用前提**：旧仓库 `LICENSE`、`COMMERCIAL-LICENSE.md`、两个独立核心包清单均指向 AGPL-3.0-or-later 或对应授权安排。FarDock 尚未选择发布许可。采用原代码前先确认授权路径和第三方文件来源；若不能接受相关义务且没有其他授权，按可观察行为独立实现。不把本次临时试验当作已取得产品分发授权。

### 隔离验证

用独立临时 Cargo 工程、Rust 1.100.1、`cargo test --offline --lib`，未依赖 Tauri 或 GPUI。共 **40/40**（原有 39 项，新增合成路径用例 1 项）。试验后清理临时工程，未修改 FarDock 依赖和旧仓库。此结果不代表整套文件、Git、供应商功能已迁移。

| 抽取级别 | 原始输入（相对旧仓库 src-tauri/） | 通过项与界限 |
|---|---|---|
| 原模块按路径引用 | `history-core/src/lib.rs`、`agent-capabilities-core/src/lib.rs` | 9 项历史解析、19 项 MCP/Skills 能力识别。不是完整历史库、扩展安装器或管理界面 |
| 原模块按路径引用 | `src/features/files/commands/{bounded_read,path_guards}.rs` | 1 项限量读取、1 项路径组件比较。不能代替根目录、链接、并发写入与回收站校验 |
| 抽纯函数及对应测试 | `src/features/git/patches.rs` 的解析与反向补丁部分，配合 `partial_patch.rs` 和 `tests.rs` 的 SAMPLE_DIFF 用例 | 8 项片段/行级逆补丁构造。没执行仓库写操作；状态、Diff、监听和实际应用还需适配 |
| 抽纯函数及对应测试 | `src/features/providers/service/scope.rs` 的 `parse_provider_reference` | 2 项 v2 引用与旧格式兼容检查。没接真实配置、账号或请求，不是供应商切换验收 |

同机对两份清单执行 `cargo tree --frozen --target x86_64-pc-windows-msvc --edges normal,build --prefix none --format '{p}'`，按包名和版本去重（含根包）：FarDock 286，旧桌面包 483。后者既直接依赖 `webview2-com`，又经 Tauri/Wry 引入 WebView 宿主。不能把两个数字相减当作迁移新增依赖，更不能由此推算编译时间。抽取后按 [构建基线](../../verification.md) 复测。

### v1.0.0 时的差距与设计依据（非当前实现清单）

1. **项目树与右键**：见 `src/shared/types/index.ts` 的 Project、WorktreeRecord，`src/features/projects/components/SidebarView.tsx`、`ConfigModal.tsx`。旧版克隆是复制项目配置，不是 Git clone。FarDock v1.0.0 的 [Settings::select](../../src/model.rs) 按路径去重，[Workspace](../../src/workspace.rs) 按路径关联布局和历史。要支持同目录多配置，建议引入稳定项目 ID 并迁移关联；菜单绑定右击目标，不能隐式操作当前项目。项目、分组、工作树、批选的动作条件不同。现有左右两栏也不能直接表达向下分屏。
2. **供应商**：项目右键 `ProviderSwitchModal.tsx` 写项目或工作树覆盖；`terminal/lib/terminalLaunch.ts` 调用 `provider_scope_prepare`，按显式选择 → 活动工作树 → 项目 → 跟随全局解析。无覆盖时启动直接沿用 CLI 自身配置，不要求预先选中供应商。右栏 `ProviderQuickSwitchPanel.tsx` 是另一条链：全局预览、确认应用，或在已接管的本地路由上调整队列。不能用改标签、改全局环境或重启终端冒充热切换。建议先实现项目级选择、恢复跟随和新会话生效，再单独评估全局写入、回滚与实时路由。
3. **右栏**：`terminal/components/TerminalSidePanel.tsx`、`terminal/hooks/useTerminalToolbarRenderer.tsx` 将工具入口与可调宽的内容面板分开。建议先让「浏览文件」与右侧文件树共用项目上下文，接入懒加载、刷新、查找、预览；Git 状态和 Diff 共用文件标记。之后补编辑与 Git 写操作、模板、历史/回放、用量、资源、后台任务等。旧文件命令依赖 AppHandle、监听、编码与平台适配；Git 状态用 git2，部分操作走 Git CLI，监听经 Tauri 事件发送，均非纯算法。
4. **设置**：`src/features/settings/api/SettingsModal.tsx` 的五组导航除桌宠外，截图还有 18 个入口。基础偏好（通用、终端、快捷键、模板）、AI 与扩展（供应商、MCP 与 Skills、模型价格）、连接与数据（远程、SSH、代理、同步、历史）、工作区（Hook、状态栏、侧边栏、终端信息栏）、系统（开发者、关于）应按实际功能接入；远程、同步和路由不是放几个开关就完成。

当时提出的验收场景（本版覆盖情况见 [实测](../../verification.md)）：同一路径分别创建 Codex 与 Claude 配置，右击非当前项目切换供应商，验证旧会话不受影响、新进程按所选配置启动、恢复跟随后正常启动；重启保留独立记录。切换项目时文件树和 Git 异步结果不得串项目。升级前备份 v1 JSON，失败不覆盖原件；用临时目录验证迁移和回退。不默认改真实 CLI Home 或旧数据库。

## 旧实现与仍需验证的问题

表内路径均相对旧仓库，阅读本项目不依赖旧仓库存在。

| 已观察的事实 | 若再次评估兼容迁移，先验证 |
|---|---|
| `src/features/terminal/api/TerminalProcessManager.ts` 将启动准备交给 Tauri，终端高频数据直接走 PtyHost WebSocket | 能否保留旧 daemon 的会话语义，让原生客户端独立启动、输入、缩放和重连？ |
| `src-tauri/src/infrastructure/daemon/client.rs` 仍接收 Tauri 应用句柄；`src-tauri/src/features/terminal/commands.rs` 有版本与存活会话检查 | 哪些操作需要拆出宿主适配？新旧版本并行时如何保护活动会话？ |
| `src/shared/lib/terminalSnapshot.ts` 依赖 xterm 序列化及鼠标状态；旧项目另有键盘、输出调度契约 | 验证新模拟器的输入法、TUI、回放和状态兼容，不直接承诺沿用旧快照。 |
| `src/features/projects/api/projectStore.ts` 直接读写 SQLite；`src-tauri/history-core` 有独立 Cargo 清单 | 分开评估数据格式、业务规则和 Rust 代码复用；只用临时数据验证。 |

**规范来源**：旧项目 `AGENTS.md`、`.trellis/spec/guides/` 与架构契约提供了分诊、交付及模块边界的参考。旧项目在 `7242c67e` 已改用 mini-trellis；遗留的旧任务说明不代表有任务 CLI。FarDock 使用独立的项目记忆，现行约束以 [本项目规范](../spec/index.md) 为准。
