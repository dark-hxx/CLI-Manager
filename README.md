# FarDock 1.3.5

一个面向 Windows x64 的 Rust + GPUI 原生桌面工作台。按项目组织本地终端，在不同项目间切换，或者把 Shell 和 AI CLI 并排使用。不依赖 CLI-Manager、WebView、Node 前端或后台服务器。

[功能清单与限制](docs/功能清单.md) · [更新记录](CHANGELOG.md) · [实测与未覆盖项](verification.md)

![FarDock 1.3.5：终端空态与工具栏](docs/workspace-135.png)

## 开发中 · 工作区与集成（TEMP）

运行 `target\debug\fardock.exe`，打开设置。以下功能仅指开发版，四页的[实测与未覆盖项](verification.md)独立记录。

- **[Hook](docs/workspace-hooks-dev.png)**：通知弹框可测试，自动关闭默认 60 秒（可关，5–3600 秒）。等待确认、任务完成与进程启动、失败、退出分别勾选。可选 Windows 系统音或本地 WAV（≤8 MiB）、前台静音及后台任务栏闪烁；默认关闭声音和闪烁。
- **Claude Code / Codex 桥接**：先在「历史会话」选本机原生来源，再展开对应 CLI 卡片。开关控制新会话是否接收，**不等于已安装**。「刷新全部」只读检查当前 EXE 配置；任务和子代理两组独立确认安装、移除，安装后还需 CLI 支持和授信。任务组接收 UserPromptSubmit、PermissionRequest、PostToolUse、Stop，不接管权限决策。详见[子代理与移除步骤](#开发中--子代理temp)。
- **其他四种桥接**：Kimi Code、Pi Coding Agent、Grok Build、Antigravity CLI 只接收 FarDock 新直启的本机任务事件，默认关闭。配置根目录分别为 `.kimi`、`.pi/agent`、`.grok`、`.gemini`，目标分别是 `config.toml`、`extensions/fardock.ts`、`hooks/fardock.json`、`config/hooks.json`。要求目标父目录存在。自选目录不会改变 CLI 环境变量，须自行核对；Antigravity 状态栏与桥接共用所选根目录。Pi 和 Grok 移除时保留无事件的占位文件，不修改 Grok 跨工具设置。
- **[状态栏](docs/workspace-statusline-dev.png)**：切换 Claude Code / Codex / Antigravity CLI，支持搜索和保存方案。Antigravity 支持原生、自定义、叠加原生，六项可显隐、排序、切换彩色。Claude 可跨三行拖动、点色块换色、切换粗体和 Powerline（需支持相关字形的字体）。预览用示例，主题与宽度只影响预览。开关默认关闭，开启仅影响新会话；Claude 用临时 JSON，不覆盖外部 `--settings`，有冲突请关闭自定义状态栏。Codex 使用原生 `tui.status_line`，可用字段随版本与账户变化。
- **状态栏写入**：上面的本机会话覆盖和「检查并应用」是两条路径。后者需要单独确认，写入目标 CLI 的用户级配置，会影响从其他终端启动的 CLI。已有外部配置冲突时不接管。WSL 需手选可信发行版、已有配置目录、Python 3 和互操作。**更换或移动 EXE 前**，先用原路径移除托管配置和 Hook。写已有文件前会同目录备份，备份可能含密钥；仅恢复工作区不会撤销原生配置。
- **[侧边栏](docs/workspace-sidebar-dev.png)**：项目过滤器默认隐藏，可选全部、已开启或已置顶，批量启动受筛选限制。支持六种侧栏皮肤、8 张统计卡、7 张资源卡分别拖排；[工具栏](docs/workspace-toolbar-dev.png)提供十项显隐，时间轴（Hook 事件）和系统资源监控默认关闭。Windows 点击底部[应用内存](docs/workspace-memory-dev.png)仅修剪 FarDock 工作集，不清理终端进程，数值可回升。关闭「侧边栏快捷切换」及「一次只打开一个终端侧边面板」后，可同时打开统计与 Git。
- **[终端信息栏](docs/workspace-info-dev.png)**：16 项分 AI 与系统两组，拖柄或箭头排序。示例不是实测值。「重置顺序」保留开关，「还原默认」同时恢复默认显示项。旧布局的八项附加信息独立折叠。任务计数依赖已接入的任务事件，点等待数可跳转；今日费用按所选历史、模型与本地价格估算，并非账单。

## 开发中 · 工作台与设置（TEMP）

- [工作台底部](docs/workbench-footer-dev.png)：左下角可进入同步与备份、用量与费用、Hook 和设置。备份状态只表示本次运行是否选过本地目录，指示灯表示是否开启本地终端事件通知。打开所在目录和移除项目请右击项目。
- 终端下方默认显示今日 Token、CPU、内存、应用工作集、网络上下行和磁盘读写。先在「历史会话」选择本机来源；今日用量按本地日期统计，约每分钟更新，未选来源或不可用显示 `—`，部分统计带 `*`。系统速率等待采样时也显示 `—`。
- 旧版默认布局自动更新，自定义布局和开关保留。要切换到图中布局，进入 **设置 → 终端信息栏**，开启显示并点「还原默认」。点设置页右上角 **×** 或按 Esc 返回，未保存时先处理提示。

## 开发中 · AI 与扩展（TEMP）

运行 `target\debug\fardock.exe`，进 **设置 → AI 与扩展**。[供应商](docs/provider-settings-dev.png) · [MCP](docs/mcp-dev.png) · [Skills](docs/skills-dev.png) · [验证与限制](verification.md)。下面是相对 1.3.5 的增量，未发安装包。

- **供应商目录**：全局目录不显示目标项目；绑定时在详情或右侧供应商面板核对项目。选 Claude Code 或 Codex；行末「…」或 Shift+F10 可编辑、复制、设工作区默认、调序、删除。副本是独立记录，不复制密钥、禁用状态或绑定。新建和编辑可从本地候选选模型；手动获取的结果与本地候选分开。Codex 取显式模型 → 专属 TOML → 已启用的通用 TOML，再映射一次。Claude 支持 Sonnet / Opus / Fable / Haiku / 子代理，按角色配置显示名、请求模型和可用的 1M 标志。用「生效预览」核对，不代表接口端支持该模型。
- **[编辑供应商](docs/provider-form-dev.png)**：在表单中选密钥用于编辑和查询模型，不会自动激活。切换地址或所选密钥会清空输入的替换值。Header 与 Body 分开校验；原生直连只支持 Codex 的 `reasoning.effort`、Claude 的 `thinking.budget_tokens`，不做跨协议转换。Claude 可选 API Key / Auth Token，完整地址仅支持标准 `/v1/messages` 后缀。专属文档自动生成至首次手动编辑，重开已有文档不自动覆盖。
- **[完整配置](docs/provider-document-dev.png)**：详情按文件编辑 Codex 的 `config.toml`、受保护的 `auth.json` 或 Claude 的 `settings.json`。保存只更新 FarDock 目录中的这家供应商。通用、专属 TOML / JSON 单份最多 512 KiB，可含 MCP 工具表、数组、命名 profiles 和未知扩展项。认证文档只允许 apikey 模式及已有密钥的占位符，真实密钥走 API 密钥页。请只粘贴可信配置：其他内容以明文保存，CLI 可能执行其中的 MCP、Hook 等命令。凭据检测不能识别所有秘密。
- **核对配置**：生效配置页可切换源文档、类型通用、供应商配置、生效配置和实时差异。实时差异只比较所选本机 CLI Home 配置与新会话覆盖字段，不展示本机文件内容，不代表远端实测。托管 Codex 仅投影选中的供应商表；不带入来源 Home 的项目授信、Hook 状态、状态行或提示记录。旧字段 `disable_response_storage` 保留原文但不传入进程。CLI 是否接受扩展字段取决于本机版本。
- **目录与通用配置**：悬停或键盘选中可见更多操作；看状态点提示区分就绪、缺项和禁用。行内开关或 Ctrl+D / Ctrl+E 停用、启用；已绑定或作为默认的供应商不能停用。展开通用配置，粘贴文本或用 Enter 插入换行，支持多行选区、撤销与重做，直接显示原文。Ctrl+Enter 校验，Ctrl+S 保存。通用配置只影响启用继承的供应商，清空后保存即移除。
- **CLI Home**：输入或选择含 `.codex` 或 `.claude` 的可信本机父目录，检查后另点「保存 Home」。新建对应 CLI 时设置 `CODEX_HOME` 或 `CLAUDE_CONFIG_DIR`；自动模式下优先沿用已有变量。历史目录须另点「采用此历史来源」。扩展也按当前 Home 定位，换路径后核对旧 Hook、续聊和新进程，原目录不会被迁移或清理。
- **路由**：同一工具按项目指定 → 工作区默认 → CLI 自身配置。修改默认需确认；清除后，未指定的项目恢复 CLI 默认。已有标签保留启动时的名称和进程。此处不接管 HTTP、不向 CLI 全局文件写入供应商，也不做自动故障转移。目录、Home、路由可用 Ctrl+1/2/3 切换。
- **MCP 与 Skills**：顶部切换，Ctrl+F 搜索。拖动左侧手柄，或点手柄后 Alt+↑/↓ 排序；有筛选时只调整可见项。单个 MCP 可在表单、逐项参数和 JSON 之间切换；编辑后确认只保存本地定义。项目扩展单独投放，不跟随全局开关。
- **MCP → 保存到 CLI**：行内点 Claude Code 或 Codex 图标只记录选择。「配置预览」可独立核对各 CLI 将使用的托管片段及本地清单。保存时逐个核对路径、命令和参数，确认才增改或移除 FarDock 托管项。离开时可选稍后处理，待保存选择随工作区保留。只支持非敏感的 stdio `command` / `args`。**CLI 加载配置时可能执行这些命令**，仅选择可信来源。
- Claude 默认目标为 `~/.claude.json`，手选 Home 或显式设置环境变量时为 `<CLAUDE_CONFIG_DIR>/.claude.json`；Codex 为 `<CODEX_HOME>/config.toml`。写已有文件前在同目录保留原件 `*.fardock-*.bak`，可能含敏感内容，请妥善保管。外部同名、托管项被改或确认前原文件变化均拒绝覆盖。回退时先停用相关 CLI，核对后单独还原对应文件；仅还原工作区不能撤销原生写入。
- **Skills 技能库**：扫描后勾选导入，展开查看来源、可用版本、提交、正文及最近安装结果。点击行内 CLI 图标可预览并确认复制到当前 Home；同内容复用，不同内容不覆盖。每个引用最多保留 8 个不同 CLI / 路径的最近结果，旧记录不会推测 GitHub 来源。移除引用不删文件。安装记录和磁盘复查都不代表 CLI 已加载。
- **Skills → 从 GitHub 安装**：填公开仓库 `owner/repo`、仓库网址、tree 目录或 SKILL.md 链接，按需指定分支、标签、提交或子目录。分支名含 `/` 时填完整引用。扫描后勾选，默认仅入 FarDock 库，F4 可选额外复制到本机 Claude Code 或 Codex 的已存在配置目录下的 `skills`。下载后核对提交、正文、文件和目标，点「信任并安装」才写入。入库后也能从「项目扩展」另行投放。
- **[模型价格](docs/model-pricing-dev.png)**：新工作区和首次初始化的空价格表提供 36 条离线参考价，不改已有的非空价格表；初始化后主动删完也不会重建。「识别本地模型」汇总供应商与已选历史目录，不限最近 80 个文件，达到读取上限会提示。可搜模型、别名、供应商、报价平台和源 ID。「…」中可本地匹配或粘贴导入。
- **[同步与确认](docs/model-pricing-flow-dev.png)**：「同步缺失价格」忽略搜索，处理所有缺价模型；「同步当前范围」按筛选与搜索，行内刷新仅同步该模型。每次最多 500 个目标。只下载 LiteLLM、OpenRouter 公开价表，在本机匹配，不上传本地模型、历史或密钥。下拉换源，逐条或按筛选批量确认后生效。预览中的 `*` 表示该分项未报价：沿用原价，没有原价才按 0；明确报 0 才会清零。悬停来源可看报价时间。旧记录不会凭空补齐来源或恢复此前已覆盖的价格。
- **费用估算**：按美元/百万 Token，历史统计与终端信息栏都按完整模型 ID 查本地价表。当前标签已关联本机 Codex / Claude Code 主会话时，约每 4 秒检查一次记录；累计含续聊前用量，不含子会话。缺价或记录不全可能少计，不是今日总额或实际账单。

[联网功能实窗](docs/online-extensions-dev.png) · 两项均按需联网。Esc 取消下载，已开始的本地发布需等待结束。报价缓存只在内存中保留有效期 2 分钟，过期须重新同步。GitHub 包存放在工作区目录的 `skills/github/<owner>/<repo>/<commit>/<name>`；不覆盖同名不同内容。移除引用或还原工作区不会删除文件、撤销 CLI 或项目副本。回退前请核对并另存工作区和各副本；只清理确认未改动的安装目录。

## 开发中 · 子代理（TEMP）

[开发版实窗](docs/subagents-dev.png) · [验证范围](verification.md)。运行 `target\debug\fardock.exe`，不是 1.3.5 发行版。子代理由 Codex 或 Claude Code 自行派发，FarDock 只跟随本机转录，不创建 AI 请求、Shell 或额外的终端进程。

1. 打开 **设置 → 历史会话**，选自己的 Codex `sessions`（通常为 `%USERPROFILE%\.codex\sessions`）或 Claude Code `projects`（通常为 `%USERPROFILE%\.claude\projects`）。选主会话，点「子代理」看历史；←/→ 切任务、F5 刷新、Esc 返回。
2. **不改 CLI 配置也能用**：在当前本机终端的标签栏点分支图标，选同项目目录、同工具的主会话 →「关联终端」。已关联时可从子窗顶部重新关联。普通本机 Shell 也可以手动关联。仅当前标签有效，不用最新文件猜所属会话。
3. **可选自动分屏**：先选与当前 CLI Home 一致的原生历史目录，再进 **设置 → Hook**。在「Hook 通知弹框」中打开「子任务分屏」，在对应工具的「子代理」行点「检查安装」，核对配置路径和程序路径后确认。仅合并 SessionStart、SubagentStart、SubagentStop；也可以复制片段自行合并。需要 CLI 版本支持并启用这些 Hook，按 CLI 提示审阅信任；FarDock 不改 Codex 的 features.hooks 或信任状态。**安装、更换来源后从 FarDock 新开对应 CLI**。仅收到事件、未写出有效消息时不弹窗。
4. 分屏里切换「对话 / 执行记录」，可展开工具详情、长文本和复制单条。宽窗可切换方向，窄窗上下排列。点入只读区后普通输入不会转给主终端，Esc 或点击终端回去。自动打开的窗格在全部结束后按通知弹框设置延迟收起（默认 60 秒，可关闭）；主动点开阅读时保留。收起不终止任务。正文和工具输出可能含敏感信息，请只选可信来源、谨慎复制。

**卸载与回退**：此操作按当前 Windows 用户配置，其他终端启动 CLI 时也可能调用 Hook；无 FarDock 通道时不收集内容。关闭自动分屏、移除历史来源、回退工作区均不会卸载 Hook。移动或删除开发版 EXE 前，在相同来源、同一程序路径展开对应工具，对已安装的任务状态、子代理分别点「检查移除」并确认，重开 CLI。若已换路径或混合其他配置，手动核对 Codex `hooks.json` 或 Claude `settings.json`，仅移除对应 `--subagent-hook` 命令组。改已有文件先在同目录创建 `*.fardock-*.bak`，**可能包含原配置中的凭据**，勿上传或提交；恢复前确认没有后续修改。

## 开发中 · 基础偏好（TEMP）

[四页实窗](docs/preferences-dev.png) · [验收与限制](verification.md)。以下改动只在源码和开发版，**不在 1.3.5 发行包中**。开发版请[独立启动](#构建)，不要和发行版共用配置。

- 通用 → 数据存储：查看当前和默认目录、配置和备份大小，手动刷新；只统计当前目录下符合 FarDock 命名的文件，不递归、不清理。
- 终端 → Shell / 终端类型：扫描、启停、设默认或添加受信任的本机 `.exe`，不接受命令行参数或链接。扫描不启动程序。默认或项目已绑定的 Shell 须先解除绑定；停用不会关掉原标签。移除自定义项需先关闭相关标签，确认后移除对应启动记录，不删除程序。默认、项目和新标签的列表只显示已启用项。
- 快捷键：第 21 项是文件树或只读预览的「复制 AI 路径」，默认 Alt+P，原绑定占用时不覆盖。格式为 `@src/main.rs` 或 `@src/`，不会发送到终端。工作台有多个标签时可松开鼠标侧键前后切换。
- 模板：可按作用域筛选。全局模板可只存名称，命令补齐后才可复制或填入；项目和会话仍需实际命令。搜索时可用 ↑↓ 和 Enter 选择。

## 开始使用（1.3.5）

1. 在 Windows 11 x64 上解压 `FarDock_1.3.5_x64-portable.zip`，运行 `fardock.exe`；也可使用当前用户安装包 `FarDock_1.3.5_x64-setup.exe`。本地构建未签名，没有发布到远端。
2. 左上「＋新建」或蓝色文件夹加号 → 输入目录名 → Enter。**右击该目录 → 新增终端**，选择或输入可信的本地工作路径，分别选择 [CLI](docs/cli-130.png) 和 [Shell](docs/shell-130.png)，确认后创建并启动。仅想开命令行就选「不使用 CLI · 仅 Shell」。显式打开已有文件夹仍可用 `Ctrl+O` 或 `fardock.exe "D:\work\项目 A"`。
3. 标签旁「＋」启动项目的普通 Shell，下拉箭头选择本次会话的 Shell 或 CLI。支持 CMD、Git Bash、Windows PowerShell、PowerShell 7 和 WSL；CLI 支持 claude、codex、pi、agy、grok、opencode、gemini。工具需自行安装，CLI 从本机 PATH 查找 .exe / .cmd，跳过项目自身。CLI 由 Windows 直接启动，选择 WSL 不会把 Windows CLI 转到 Linux 中运行。
4. 点顶栏的左右或上下分屏图标显示另一个活动标签（没有时新建终端），点击面板切换输入焦点。合并只隐藏另一侧。退出应用会关闭终端；再次打开只恢复项目和偏好，**不会自动恢复进程或对话**。需要续聊时，从历史会话确认启动新的 CLI 进程。

### 项目、供应商与侧栏

- **建目录**：行内输入时按 Esc 取消。[右击目录](docs/folder-130.png) 可新建子目录、添加终端、重命名、标色，也可启动或确认停止整个目录（含子目录）的终端。右击空白区在根级创建，右击项目新增终端预填其路径。
- **移动和排序**：拖住项目或整个目录，放在目录行中间即移入，放在行的上、下边缘按插入线排序。拖到项目树标题或下方空白区回到根级，Esc 取消。拖动置顶项目会取消置顶。目录只组织工作台，不移动磁盘文件；「删除目录」将子项提升一级，保留项目与会话。
- [右击项目](docs/project-menu-130.png) 可[修改终端](docs/edit-130.png)的名称、路径、分组、工具、参数、环境变量和标记，置顶、分屏或打开外部 CMD。双击打开终端。悬停项目行可直接置顶、取消置顶或启动。「克隆项目配置」只复制配置，不是 Git clone；同一磁盘路径可分别绑定工具和供应商。Ctrl+单击项目或目录加入已选，再点「启动已选」。
- **启动参数**仅用于项目设定的 CLI。按空白分词，含空格用单引号或双引号包住，不能输入命令控制符。环境变量使用 JSON 字符串键值对，如 `{"BUILD_MODE":"test"}`，用于之后的新会话。修改路径前先关掉该项目的活动会话。参数、环境、持久模板、扩展清单都以明文保存，不要填写敏感信息。
- 右击目标项目 → **切换供应商** → 选 Codex 或 Claude Code → [新增供应商](docs/provider-form-131.png)。也可从设置 → 供应商进入。输入名称、可信的 API 基础地址（HTTPS 或本机回环 HTTP）与模型；不要拼上具体请求路径。填写 API 密钥后可点「获取模型」从该地址查询，或手填。模型映射按启动时的主模型名匹配，如 `local-second → mapped-model`。
- **先保存，再绑定**。允许先存不完整的配置；补齐地址、模型和密钥后点列表项绑定到目标项目，点「新开」验证。选「跟随 CLI 默认配置」取消该工具的绑定。[项目名旁的小标签](docs/provider-tree-131.png)只显示项目默认 CLI 的绑定，悬停查看全名。旧会话不受影响，终端标签保留启动时的供应商名。
- **管理与预览**：Ctrl+F 搜名称、模型、分类或地址，Enter 打开首个结果，1.3.5 的 Tab 切换基本信息、生效配置、API 密钥与关联项目（TEMP 托管配置第四页改为完整配置，关联项目移至基本信息；文档内 Tab 缩进）；可拖动排序。启用通用配置时同一 CLI 共用，[按层合并](src/provider/config.rs)对象，专属值和数组覆盖通用值。修改共享配置会影响关联项目之后的新会话；在目录里可独立编辑通用配置。先解除所有绑定才能禁用或删除；重新启用不会替项目绑定。
- **托管 Codex（TEMP）**：新会话按合并后 TOML 的 `model_provider` 选择表（非内置 ID，1–64 个 ASCII 字母、数字、下划线或短横线）。未指定则取唯一的 `[model_providers.<ID>]` 表名，多表须明确选择，均未配置时用原版新建模板的 `custom`。基础地址以表单为准，模型目录只能指向该端点的 `/models`。支持 `[features]` 下的 `fast_mode`、`enable_request_compression`、`api_key_model_discovery`。
- **认证**：只在密钥栏填写凭据。选中表的 `env_key` 可指定专用变量名（如 `TEAM_API_KEY`，限 ASCII 字母开头、仅字母数字和下划线、以 `API_KEY` 或 `_API_KEY` 命名，最多 128 字符），省略时按供应商记录生成。密钥仅进子进程环境，不从 TOML 读取。托管模式 `requires_openai_auth` 生效值为 `false`，避免进入原生登录页。旧开发版不识别新增 TOML 选项，回退请先恢复旧工作区副本。
- **续聊提示供应商不一致（TEMP）**：退出旧版、打开新版，从「历史会话 → 继续会话」重新选择并核对目标。这条路径使用原记录的供应商 ID（包括旧版 `fardock`），不从记录读取服务地址或密钥。缺失 ID 时沿用当前配置。内置供应商或同名原生表另带认证、请求头、查询参数时，请用原 CLI 配置。已运行的 Codex 内输入 `/resume` 不会重新生成启动参数；不同 ID 请通过 FarDock 历史页启动。
- **密钥和协议**：每个托管供应商可保存 32 条密钥。在详情 → [API 密钥](docs/keys-133.png)点「新增密钥」或 Ctrl+N。第一条自动激活，此后手动切换；排序不改变当前项，删除当前项需指定另一条已启用的密钥（最后一条须先解绑所有项目）。Windows 当前用户 DPAPI 加密。供应商表单留空保留全部，输入仅替换当前项；更换地址前先移除候选，再重填或移除当前项。密钥只填在专用栏；名称、备注、自定义请求头、其他配置以明文保存。只使用可信的端点、项目和本机 CLI，运行时密钥会进入 CLI 子进程环境。跨机器或用户迁移后应重新填写。
- 托管 Codex 使用 Responses 和 `--profile`，需要支持 `<名称>.config.toml` 的 Codex（已测 0.178.0）及可写的本机 Codex Home。启动时在其中创建随机命名的 `fardock-*.config.toml`，随 PTY 正常退出清理；应用被强制终止时可能残留。Claude Code 使用 Anthropic Messages 和临时 `--settings` 文件。不覆盖全局配置，不做跨协议转换或热切换。旧版本地引用从「引用已有配置」单独添加，仍需本机已有 profile 或 settings 文件。
- [右侧文件树](docs/files-132.png)按目录用途、文件名和扩展名显示图标，目录汇总已扫描的 Git 状态；可展开目录、预览 UTF-8 文本、复制相对路径。Git 面板依赖 PATH 中的 Git，分组显示变更、查看 Diff 和预览未跟踪文件。按类型筛选、折叠文件夹或切换平铺。外部变更后点刷新。拖动左右分隔线调整宽度，点击活动栏同一图标收起面板。

- [**文件、Git 与项目扩展实图**](docs/projects-133.png) · **右栏文件操作**：点击工具行左侧回到项目根目录，在当前目录创建实际文件或文件夹。树获得焦点后 Alt+N / Alt+Shift+N 新建，选中项按 F2 或悬停点铅笔重命名。文件面板 Alt+F 递归搜索路径，↑/↓ 选择，Enter 预览文件或定位目录。Esc 取消；新建与改名不覆盖已有内容。这与左侧「＋新建」的工作台分组不同。
- **[编辑文件](docs/workflow-134.png)**：预览 UTF-8 文件后点铅笔或在面板聚焦时按 Ctrl+E，Ctrl+Z / Ctrl+Y 撤销与重做，Ctrl+S 保存。外部更改后拒绝覆盖，可复制草稿再重新打开。返回树、切换项目保留内存草稿，Esc 可确认放弃；退出后草稿不保留。
- **Git → 变更**：右侧「＋ / −」→ 核对项目与路径 → 确认暂存或取消暂存单个文件，Esc 取消。只改本地索引，支持没有提交的新仓库。部分暂存时会替换整个文件的暂存版本，注意保留仅存在于暂存区的内容；发现外部修改时应刷新后再操作。
- **Git → 提交已暂存**：在仓库根目录输入单行说明，Ctrl+Enter 核对分支和文件，再点「确认提交」。仅创建本地提交，成功打开日志；不含未暂存内容。需仓库已配置本地 `user.name` 和 `user.email`。不执行 Git 钩子，不签名，不推送；有这些要求请用自己的 Git 工具。
- **Git → 历史**：[底部日志](docs/git-log-130.png) 左侧筛选本地/远程分支和标签，单击查看该引用，不切换工作树；中间按提交标题、作者、SHA 检索最近 200 条；右侧查看所选提交的父提交、可折叠目录树和逐文件增删行数。Tab 切换搜索框，↑/↓ 选择提交，Esc 关闭。浏览历史不写索引，不访问远端。
- [命令模板](docs/preferences-135.png)：设置或右栏 ⌘，下拉选择全局、指定项目或当前会话。编辑已保存模板时不能改作用域；会话模板只保留在内存中，会话结束或重开即清除。可用 `${projectPath}`、`${projectName}`，预览替换结果后复制或填入同项目选定的普通 Shell，不发送回车。不自动转义路径，请按所用 Shell 检查引号。
- **设置 → MCP 与 Skills**：前两个标签管理 FarDock 本地清单。可新建、重命名、编辑、预览、导入与导出非敏感的 `{"mcpServers":{"example":{"command":"example","args":[]}}}` 格式 JSON。编辑时 Ctrl+S 预览，再按 Enter 确认；文件导入仅新增，不合并同名项或覆盖文件。Skills 手选含 SKILL.md 的本地目录或扫描其直接子目录，刷新引用状态时不读正文。
- **项目扩展**：项目右键或 MCP 与 Skills → 项目扩展，核对目标。勾选 MCP（Ctrl+A 全选），Ctrl+S 仅预览，确认后新建 Claude 项目 `.mcp.json`，或向已有支持格式的文件中补入缺项。同名不同内容会拦截整批；不会移除未选项。合并前原样备份到同目录 `.mcp.json.fardock-*.bak`。中断后请核对文件，必要时停用相关 CLI 并用该备份还原。
- **本地 Skill**：可将已审阅的单个目录复制到项目 `.claude/skills/<名称>` 或 `.agents/skills/<名称>`，不覆盖既有内容。请只选择非敏感清单与目录。FarDock 不执行扩展；复查只说明文件状态，CLI 随后可能加载执行。注意项目文件及备份也可能进入 Git。

### 设置与连接

[五组 17 个设置入口实图](docs/settings-132.jpg) · [逐图范围与还未完成的部分](.trellis/research/gpui-migration.md#截图逐项复核)

- **[通用设置](docs/preferences-135.png)**：新配置按 Windows 界面语言选择简中或英文，可改为固定语言。浅色、深色各有 12 套配色，跟随系统时分别选择。精致图标可切回经典。搜索系统字体，调节界面字号（11–18 px），用色板或 #RRGGBB 调正文色；颜色与背景过近时保留选择，暂用主题色。
- **终端设置**：字体和字号（8–32 px）与界面分开；主题库可搜索 65 套配色或跟随应用的配色映射。预览与实际网格共用颜色，文字、光标、背景可单独覆盖与还原。扫描只检查本机内置 Shell 对应的可执行文件，不代表 WSL 发行版或程序可用。默认 Shell 受项目设置覆盖；回滚 1,000–50,000 行，低内存模式限 1,000 行，均只影响新会话。
- **快捷键**：搜索命令或组合键，录制、清空或恢复 20 个动作，冲突保留原值，Esc 取消。命令模板和历史会话默认未绑定。直启 AI CLI 可选择 Shift/Ctrl/Alt + Enter 换行，普通 Shell 不接管此设置。下表是默认值。
- **SSH 主机**：手动添加，或点击粘贴并确认简化 OpenSSH 片段（Host、HostName、可选 User/Port）。可在当前项目点连接，或在新增、修改终端时选「默认连接」。SSH 使用系统 OpenSSH 与本地工作目录，不保存密码。显式启动才连接；打开文件夹不自动连接。文件、Git、Shell 和 AI CLI 仍在本地。引用中不可删除，已有标签保留启动快照。
- **代理**：仅对新开的本机 AI CLI 设置 HTTP_PROXY、HTTPS_PROXY、ALL_PROXY 和 NO_PROXY。项目显式环境优先，其次为项目代理选择（跟随、直连、全局、继承系统），跟随时按 CLI → 全局 → 系统环境取值。不改系统代理、普通 Shell、SSH 或获取模型请求。工具是否支持取决于各工具实现。
- **历史会话**：在设置、项目右键或右栏进入，手动选择自己的 Codex `sessions` 或 Claude `projects` 本地目录。选择会话，按 Enter 或「继续会话」核对项目、CLI 和当前供应商，确认后在新标签启动。仅支持 CLI 原生来源下带有效会话 ID、同工作目录、同默认工具的本地项目；副本仅供查看与统计。不会沿用项目的自定义启动参数；续聊标签退出或启动失败后，点「重选会话」回到项目历史，再次核对目标。**原生 CLI 可能将对话发给当前供应商**，请先确认。启动记录与此功能分开。
- **用量与费用**：从历史页切换，或从右栏统计进入。按全部项目或工作目录统计所选记录（每来源最近 80 个文件）；输入、输出、缓存读、缓存写分类计数。按当前本地价格表计算已定价部分，点铅笔可维护单价。缺价、超限和不完整的记录不会按完整账单展示，不能用于核实账号余额。
- **模型价格**：从托管供应商发现模型及映射，支持逐个编辑或粘贴五列 CSV/TSV（模型 ID、输入、输出、缓存读、缓存写；美元/百万 Token），预览后确认。输入用量可试算，不是实际账单。
- **工作区**：Hook 记录可选的本地终端启动、失败和退出通知。状态栏为新 Codex 进程配置原生字段；终端信息栏是 FarDock 自己的显示，可显隐、排序。侧边栏可调项目密度和面板顺序。右栏提供实时资源、模板、历史和全屏。开发者页可复制不含路径与正文的诊断，或减少新终端回滚行数。
- **同步与备份**：这是本机手动备份，不是云同步。选择本地目录生成加密的 `.fardock` 全量配置（上限 8 MiB，限原 Windows 用户和设备）。不含项目文件、会话正文和运行进程。恢复需先关闭所有标签、处理文件草稿、导入预览并二次确认；已有配置会在原目录另存 `workspace.before-restore-*.json`。回滚时退出程序，保留当前文件，再复制该副本为 `workspace.json`。仅恢复可信备份。

| 快捷键 | 操作 |
|---|---|
| Ctrl+O / Ctrl+1…9 | 打开目录 / 按树中可见项目顺序切换 |
| Ctrl+Shift+T / Ctrl+Shift+W | 新建终端 / 关闭当前会话 |
| Ctrl+Shift+1 / Ctrl+Shift+2 | 当前项目启动 Codex / Claude Code |
| F11 / Alt+←、→ | 全屏 / 切换标签，左右分屏优先切换焦点 |
| Ctrl+Tab / Ctrl+Shift+Tab | 下一个 / 上一个标签（跨项目） |
| Ctrl+Shift+D / Alt+方向键 | 分屏或合并 / 左右或上下切换焦点 |
| Ctrl+Shift+E / G / P | 文件 / Git / 供应商 |
| Ctrl+Shift+F | 查找当前终端，Enter 向前查较早结果、Shift+Enter 查较新结果，Esc 返回 |
| Ctrl+Shift+C / Ctrl+Shift+V 或 Ctrl+V | 复制选区 / 粘贴。右键有选区则复制，否则粘贴；多行需确认 |
| Shift+PageUp、PageDown / Shift+Home、End | 翻页 / 滚到最早或最新，备用屏让给终端程序 |
| Ctrl+加号、减号、0 | 调整终端字号 / 重置 |
| Ctrl+Shift+B / Ctrl+Shift+H | 切换侧栏 / 启动记录 |
| F4 / ↑↓ / Enter | 终端表单中打开 Shell 下拉列表 / 移动 / 选中 |
| Ctrl+N / Ctrl+S / Ctrl+F | 命令模板中新增 / 保存 / 搜索 |
| Ctrl+逗号 / Esc | 设置 / 返回工作台或取消确认 |

## 本地数据与卸载

- **TEMP 工作区 v8**：仅开发版采用。首次写回旧配置前保留原字节，例如 v7 生成同目录 `workspace.v7.json`，同名不同内容拒写。1.3.5 不读 v8；如需回退，请先退出、另存 v8，再把原 v7 备份复制为 `workspace.json`。新设置不随旧备份恢复。**开发版之间同为 v8 不再自动备份，试用前请退出并另存配置。** 旧开发版可能忽略本轮的 workspace_info、codex_status、Claude 布局、侧栏皮肤及通知设置，也可能忽略默认供应商、Home、角色，拒读包含 TOML model、扩展排序、CLI 选择、托管定义或安装记录的配置，或在写回时丢失报价源 ID、时间、未报价分项及初始化标志；回退请用匹配的旧副本。

- 配置位于 `%LOCALAPPDATA%\FarDock\workspace.json`，便携版也使用这个位置。使用独立的绝对目录可隔离数据：`$env:FARDOCK_HOME = 'D:\test\FarDock'`。同一目录仅首个实例可写；看到存储错误时不要依赖本次更改。配置损坏或版本不受支持时先退出并备份原文件，移开后重开可从空配置开始。
- **从 1.0.0 至 1.3.2 升级**：先退出旧版。首次写回 v7 工作区前，应用会原样备份原来的 `workspace.json`，对应文件为 `workspace.v1.json` / `workspace.v2.json` / `workspace.v3.json` / `workspace.v4.json` / `workspace.v5.json` / `workspace.v6.json`。旧版托管密钥的密文原样保留为第一条当前密钥。旧分组会转换为目录，已有目录和项目 ID 不变；原有工具选择保留。若同名备份与原件内容不同，应用停止写入；请退出，妥善保留两份文件，移开冲突备份后重试。
- **1.3.3–1.3.5**：工作区仍为 v7，不自动备份或迁移。切换版本前先处理未保存的草稿、退出全部实例并另存 `workspace.json`。旧版回写会丢弃新增偏好、将超出旧范围的终端字号限制到 11–26。回退建议使用对应版本的配置副本。
- **回退到 1.3.2 或更早**：先退出所有实例并另存新版配置，再将对应旧版备份复制为 `workspace.json` 并换回匹配的程序。早期版本不能读取 v7，备份不含升级后的更改。任何配置回退都不会撤销文件保存、扩展写入、Git 暂存或提交。
- 保存偏好、目录、供应商配置和绑定、上次选择及最近 50 条启动元数据。清空记录不关闭进程；右击项目选择「移除项目」会关闭该项目的终端并清掉相关记录和该项目的专属模板，不删除项目文件。FarDock 不保存终端正文；Shell、CLI 本身的配置、历史、网络和费用仍由对应工具管理。
- 安装版位于 `%LOCALAPPDATA%\Programs\FarDock`。关掉全部实例后可在 Windows「已安装的应用」卸载，或移除解压目录。卸载保留工作区数据。回退时关闭应用、换回原程序并恢复兼容的配置备份。本版不读写旧 CLI-Manager 数据，可直接切回旧应用。

## 构建

使用 Windows x64、Visual Studio C++ Build Tools（MSVC 和 Windows SDK，含 rc.exe）、rustup。仓库固定 Rust 1.100.1；首次安装和下载依赖需要网络。如找不到资源编译器，请从 VS 的开发者 PowerShell 运行。开发无需构建安装包。

```powershell
rustup component add rustfmt clippy
# 在独立的 PowerShell 窗口中使用专用目录，不覆盖发行版工作区
$env:FARDOCK_HOME = Join-Path $PWD '.codex\dev-profile'
cargo run --locked
cargo fmt --all -- --check
cargo check --workspace --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

打包另需 Python 3（已测 3.12）与 NSIS 3（`makensis.exe` 在 PATH 或默认安装目录）。脚本使用 Cargo 报告的二进制路径、校验 x64 和产品版本、收集第三方许可，生成安装包及便携 ZIP，并输出 SHA-256。开发和正式包文件名不同，测试时请设置独立 `FARDOCK_HOME`。

```powershell
.\scripts\package.ps1 -Profile dev   # 开发包，复用 dev 缓存
.\scripts\package.ps1                # 正式包，输出到 target/dist/
```

## 开发导航

从 [AGENTS.md](AGENTS.md) 了解协作规则，在 [工程规范](.trellis/spec/index.md) 查看 GPUI、Rust 与终端的开发要求。[迁移研究](.trellis/research/gpui-migration.md) 记录旧项目边界和技术选型。

## 项目记忆

使用 **mini-trellis 0.4.6**，不依赖完整 Trellis 的任务工作流。项目已有配置，克隆后不要重新运行 `init`。

1. 在仓库根目录使用 Git 和 Python 3（本项目在 Windows、Python 3.12 上验证）。首次使用当前工作副本时设置个人开发者名；已初始化则直接查看上下文：

   ```powershell
   python -X utf8 .trellis/scripts/init_developer.py my-name
   python -X utf8 .trellis/scripts/get_context.py --json
   ```

2. 在 Codex 中检查项目配置，按需通过 `/hooks` 审核项目的 SessionStart；Claude Code 使用项目内的 `.claude/settings.json`。启用后新开会话检查是否出现 [知识入口](.trellis/index.md) 的条目。未授权钩子时直接读取入口即可。钩子使用 `python`，不需要全局 Node 工具。

3. 检查接入或检索项目文档（需要 Node.js ≥ 18.17 和 npm）：

   ```powershell
   .\scripts\trellis.ps1 doctor
   .\scripts\trellis.ps1 mem recall "GPUI"
   ```

   脚本只为当前命令选择可用的 Node（兼容 nvm-windows），首次运行可能由 npm 下载固定版本，不切换全局 Node。其他环境可用 `npx --yes mini-trellis@0.4.6 doctor`。升级前先运行 `.\scripts\trellis.ps1 refresh --dry-run` 检查差异。

## 记录什么

- [spec](.trellis/spec/index.md)：已确定的长期规则。修改原条目并同步领域索引，避免维护多份副本。
- [research](.trellis/research/README.md)：能支持未来决定的研究，写清证据、适用范围和未决问题。
- [workspace](.trellis/workspace/index.md)：值得按日期查找的里程碑和交接，非每轮对话流水账。开发者标识和运行状态只保存在本地，日志可随仓库共享，禁止写入敏感或私人内容。

可直接让 Codex 使用 `$mini-trellis-remember`，或在 Claude Code 中用 `/mini-trellis:remember`。记录默认不自动提交。手动记录示例见 [工作区说明](.trellis/workspace/index.md)。

## 工具来源

项目内的 mini-trellis 脚本、技能、钩子和托管说明由 [mini-trellis](https://github.com/Tiger-zzZ/mini-trellis) 生成。其 [版权说明](.trellis/COPYRIGHT) 和 [许可](.trellis/LICENSE) 随工具保留，不在此为 FarDock 应用选择许可证。
