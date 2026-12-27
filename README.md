# CLI-Manager · GPUI

`clim-gpui` 是 [CLI-Manager](https://github.com/dark-hxx/CLI-Manager) 的 Rust + GPUI 桌面分支，面向 Windows x64。不依赖 Tauri。首次启动在当前工作区为空、配置可写且没有待处理终端恢复确认时，会只读探测旧版 CLI-Manager 默认 `.cli-manager/cli-manager.db`；检测到后先询问是否打开导入预览，拒绝不写数据，同意仍需在预览页再次确认才会写入。也可在设置中手动导入旧版工作区配置。[功能清单](docs/功能清单.md) · [界面迁移计划](docs/GPUI界面迁移与验收.md) · [更新记录](CHANGELOG.md) · [验证与限制](verification.md) · [资源来源](assets/README.md)

## 项目、供应商与侧栏

左上角「＋新建」创建项目，旁边的文件夹加号创建分组目录。按 `Ctrl+O` 打开本地文件夹，`Ctrl+P` 打开命令面板，`Ctrl+K` 搜索历史会话。右上角命令模板提供快速执行，命令面板和设置页的模板只填入，不发送回车。

右击项目选择「切换供应商」，更改对新会话生效。非回环 HTTP 会明文传输密钥和会话内容，建议优先使用 HTTPS。新建内置终端按项目环境、项目代理、Agent、全局的顺序应用代理；连接测试仅检查 TCP 可达性。

## 分屏与工作区

Windows 默认使用随附的 ConPTY 和 OpenConsole，改善 Codex 只能看到最后一屏的问题。需要切回默认运行时时，在「设置 → 终端 → 终端行为」关闭「Windows 终端兼容修复」，退出并重启应用。

打开两个终端，把一个标签拖到另一个终端的左、右、上或下边缘，看到半屏预览后松开。继续拖动可以嵌套分屏。拖到另一窗格中央可合并标签，按 `Esc` 取消拖动。用 `Alt+方向键` 切换窗格，双击分隔线恢复均分。

将窗格内的标签拖回顶栏可拆成独立的 Workspan 工作区。双击组合工作区的标题改名。打开「设置 → 终端 → 分屏与状态标记」可锁定布局、切换传统模式、设置批量启动方向和取消分屏行为。默认合并并保留会话，选「关闭终端」后取消分屏会关闭当前窗格的全部终端。

## AI 与扩展

在「设置 → AI 与扩展」管理供应商和模型价格。内置 MCP 与 Skills 管理已移除，不删除已有 CLI 配置与项目文件。

在「设置 → 工作区与集成 → 插件」管理已安装项，切换到「插件市场」浏览扩展。「本地安装」可选择 `.fdplug` 文件或目录。配置了市场公钥的构建可同步在线目录，下载跟随全局代理。安装不会自动运行程序；本地原生包可用「开发者与信任」添加作者公钥，测试未签名原生包须单独开启开发者模式。详见[本地插件协议与示例](docs/本地插件.md)。

## 子代理

在「设置 → Hook」检查或管理本机配置。移动或卸载程序前，先移除指向旧程序的 Hook。子代理由 CLI 自行派发。

Windows 在原目录升级后，如 Hook 仍指向同目录的旧版 `fardock.exe`，可在「设置 → Hook」选择「修复旧版 Hook」。确认后先备份，再将匹配旧版模板的回调迁至 `cli-manager.exe`。安装器不会改写 CLI 配置。其他目录、手动修改的命令及旧版状态栏命令不自动迁移。这里的旧文件名仅用于兼容旧版 CLI-Manager。

从原版切换或应用移动后，进入「设置 → Hook」，展开对应 CLI 并刷新，看到「修复旧版 Hook」后先核对位置再确认。Mac 请先将 `CLI-Manager.app` 拖入「应用程序」，退出镜像中的程序、推出 DMG，再从新位置打开。只迁移能核对归属的标准注册，不接管另一份仍存在的应用。修复后重开 CLI。需回退时，先退出 CLI，核对旧程序仍可用后再恢复同目录对应的 `*.fardock-*.bak` 备份。

Pi 和 Grok 会优先复用已识别的原版 `extensions/cli-manager-hook.ts` 和 `hooks/cli-manager.json`。如果原版和 GPUI 版同时存在有效注册，请先核对两份配置，不要重复安装。Pi 扩展内所有事件共用一个程序路径。

如果提示「修复重复审核记录」，先预览并确认。仅清理所选目录 `config.toml` 里可核对归属的重复审核表，每组保留最后一条，包括禁用决定。修复不会同时安装或启用 Hook。

排查 Hook 报错时，在「设置 → Hook」点「刷新全部」，展开对应 CLI 查看最近回调和上次失败。六种 CLI 分别记录，同一应用数据目录下不按标签或 CLI Home 区分。「已投递」只表示已写入本机队列；命令未启动、接收已关闭或记录不可写时，可能没有新记录。

托管 Codex 会在所选 Codex 配置目录保留 `fardock-p-*.config.toml`，用于记住该供应商的 Hook 审核和项目目录信任。首次使用或命令变更时，请在 Codex 的 `/hooks` 中核对后再决定是否信任，并重开 CLI。卸载不删除这些文件。

## 本地数据与卸载

Windows 工作区默认保存在程序旁的 `data/workspace.json`。macOS 适配中的默认数据目录为 `~/Library/Application Support/CLI-Manager-GPUI`，尚未发布 Mac 版。两端可用 `FARDOCK_HOME` 指定独立数据目录，必须是绝对路径。

工作区 v11 兼容读取 v1–v10。首次写回旧版本前会保存原文件（如 `workspace.v10.json`），同名不同内容时拒绝覆盖。回退时先退出应用并另存当前配置，再把旧版原文件复制为 `workspace.json`。导出备份不含代理认证。

在「设置 → 同步与备份 → 从旧版 CLI-Manager 导入」选择旧版数据目录（默认是主目录下的 `.cli-manager`）。导入器只读打开 `cli-manager.db`，按需读取同目录的 `settings.json` 和 `providers.db`。多个项目可以共用一个路径。早期 GPUI 版本只导入了第一项时，重新选择原目录即可预览补入的项目。导入器按旧项目 ID 和路径识别项目，对缺少来源记录的已有项目逐一匹配，保留已有项目的位置和启动参数。

预览默认应用旧版的兼容设置，包括外观、终端、布局、快捷键、Shell、通知、历史来源、智能命名与代理。不迁移旧版“当前供应商”选择，也不自动设 GPUI 工作区默认；GPUI 的现有默认选择保持不变。选择「保留当前设置」仍会合并项目、目录、模板、项目忽略路径、模型价格和供应商。支持原生 Codex、Claude Code 供应商和项目绑定，兼容密钥及代理凭据用本机加密。跳过 SSH 项目、历史对话、计费日志、Worktree 配置和不兼容的启动项。

确认后先在 GPUI 数据目录另存 `workspace.before-import-*.json`，再原子写入工作区。需要回退时，退出程序，另存当前 `workspace.json`，把对应的导入前备份复制为 `workspace.json` 后重新启动。

Windows 的 DPAPI 密文与 macOS 的钥匙串密钥不能互换。请为两个系统分别指定工作区，不要直接共用数据目录。

安装目录与快捷方式使用独立的 GPUI 路径；已注册的旧安装沿用原目录。卸载默认保留数据，勾选删除会同时清除目录内的备份。升级或卸载前请把备份保存到安装目录之外。

## 本地运行

安装 Rust、MSVC 和 Windows SDK 后，在仓库根目录执行 `cargo run --locked`。调试程序为 `target\debug\cli-manager.exe`。安装 Python 3 和 NSIS 3 后，可用 `.\scripts\package.ps1 -Profile dev` 构建带版本号的测试包。开发约定见 [AGENTS.md](AGENTS.md)；项目记忆工具可用 `.\scripts\trellis.ps1 doctor` 检查。

Apple Silicon 本地试验需要 Rust、Xcode（含 Metal 工具链）和 Python 3。用 `FARDOCK_HOME="$(mktemp -d)" cargo run --locked` 隔离试运行；用 `bash scripts/package-macos.sh` 构建 `target/mac-preview/` 下的临时签名 DMG。打包时验证 Pi 扩展还需要 Node.js 22.6 以上（推荐 22 LTS）。仅供开发验证，未公证，不是正式安装包。
