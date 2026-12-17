# FarDock

`clim-gpui` 是 [CLI-Manager](https://github.com/dark-hxx/CLI-Manager) 的 Rust + GPUI 桌面分支，面向 Windows x64。主干说明见原仓库，分支功能见[功能清单](docs/功能清单.md)。

## 项目、供应商与侧栏

左上角「新建」创建分组目录，右击目录添加终端。按 `Ctrl+O` 可直接打开本地文件夹。右击项目选择「切换供应商」，更改对新会话生效。非回环 HTTP 会明文传输密钥和会话内容，建议优先使用 HTTPS。

## AI 与扩展

在「设置 → AI 与扩展」管理供应商、模型价格、MCP 与 Skills。切换 CLI 配置目录前先检查投放位置。移除本地扩展不等于删除已经复制到项目的文件。

## 子代理

在「设置 → Hook」检查或管理本机配置。移动或卸载程序前，先移除指向旧程序的 Hook。子代理由 CLI 自行派发。

托管 Codex 会在所选 Codex 配置目录保留 `fardock-p-*.config.toml`，用于记住该供应商的 Hook 审核和项目目录信任。首次使用或命令变更时，请在 Codex 中核对后再决定是否信任。卸载 FarDock 不删除这些文件。

## 本地数据与卸载

工作区默认保存在程序旁的 `data/workspace.json`，可用 `FARDOCK_HOME` 指定独立数据目录。升级或回退前请把加密备份保存到安装目录之外。卸载默认保留数据，勾选删除会同时清除目录内的备份。回退时先退出应用并另存当前配置，再恢复与旧版匹配的工作区。

## 本地运行

安装 Rust、MSVC 和 Windows SDK 后，在仓库根目录执行 `cargo run --locked`。开发约定见 [AGENTS.md](AGENTS.md)；项目记忆工具可用 `.\scripts\trellis.ps1 doctor` 检查。
