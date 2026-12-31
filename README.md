# CLI-Manager

> **语言**：简体中文 | [English](README.en-US.md)

<div align="center">

**原生 Rust + GPUI 多项目 AI CLI 增强工作台**

[![Rust](https://img.shields.io/badge/Rust-edition%202024-orange?logo=rust)](rust-toolchain.toml)
[![GPUI](https://img.shields.io/badge/GPUI-0.3-blue)](Cargo.toml)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20macOS%20Preview-lightgrey)](https://github.com/dark-hxx/CLI-Manager)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/License-AGPL--3.0--or--later-blue)](LICENSE)

面向多项目并行的原生桌面工作台，不依赖 Tauri / WebView

[界面预览](#-界面预览) • [核心亮点](#-核心亮点) • [快速开始](#-快速开始) • [本地数据](#-本地数据与卸载) • [文档导航](#-完整文档与能力边界) • [交流讨论](#-交流讨论)

</div>

---

## 💡 项目简介

CLI-Manager 是一款基于 **Rust + GPUI** 构建的多项目 AI CLI 原生桌面工作台，将内置对话模式、多窗格终端工作区、Hook 实时通知与子代理分屏、13 类会话历史与用量分析、供应商故障转移中转、内置文件 / Git 工具和签名插件生态统一在同一界面中。

> **平台支持**：Windows x64（主线验证与发行） | macOS Apple Silicon（源码适配与本地开发预览中，尚未发布正式安装包）

- ✅ **原生桌面性能** — Rust + GPUI 直接绘制，无 WebView / React 运行时，Windows 随附 ConPTY 与 OpenConsole
- ✅ **内置对话模式** — Claude Code / Codex / Antigravity CLI 默认以对话方式交互，随时一键切回终端
- ✅ **多项目与自由分屏** — Workspan 工作区、嵌套分屏与跨窗格拖拽、正常退出快照恢复、资源管理器右键打开
- ✅ **Hook 通知与子代理分屏** — 7 类 CLI 桥接、桌面弹窗与 11 种第三方推送，Claude / Codex 子代理自动分屏
- ✅ **13 类会话历史与用量分析** — 全局搜索、变更 Diff、多 CLI 原生续聊、多维度看板与底栏套餐/余额监控
- ✅ **供应商目录与中转队列** — 原生 Codex / Claude Code 目录、多密钥本机加密、CC Switch 导入与最多 8 家路由故障转移
- ✅ **内置文件与 Git 工具** — 多标签代码编辑、Markdown / 图片预览、只读 Git Diff 与本地提交
- ✅ **签名插件市场与主题商店** — Ed25519 验签 `.fdplug` 扩展、内置 Claude + 24 套配色、Tap Code 等独立插件

---

## 📸 界面预览

<p align="center">
  <img src="docs/img/main-workspace.png" alt="CLI-Manager 主工作区：Workspan 分屏、项目工作区与实时用量统计" width="96%" />
</p>
<p align="center"><sub>主工作区：左侧项目分组，中间 Workspan 多标签分屏终端，右侧实时会话统计、Token 趋势与上下文构成分析</sub></p>

<table>
  <tr>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/conversation-mode.png" alt="对话模式与 Git 变更视图" width="100%" /></p>
      <p align="center"><strong>💬 对话模式 & Git 变更</strong><br /><sub>结构化气泡、工具调用、Thinking 与工作区 Diff 同屏联动</sub></p>
    </td>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/usage-analytics.png" alt="用量统计与模型成本分析" width="100%" /></p>
      <p align="center"><strong>📊 用量统计 & 成本分析</strong><br /><sub>多维度 Token 结构、缓存命中率、费用估算与趋势可视化</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/session-history.png" alt="跨 CLI 会话历史与全文检索" width="100%" /></p>
      <p align="center"><strong>🕘 跨 CLI 会话历史</strong><br /><sub>多工具会话归档、关键时间线检索与一键恢复/复用</sub></p>
    </td>
    <td width="50%" valign="top">
      <p align="center"><img src="docs/img/theme-store.png" alt="主题商店与内置配色" width="100%" /></p>
      <p align="center"><strong>🎨 主题商店 & 配色体系</strong><br /><sub>内置 Claude 与 24 套经典终端配色，明暗切换即时生效</sub></p>
    </td>
  </tr>
</table>

---

## ✨ 核心亮点

### 💬 内置对话模式与终端工作区

- **内置对话模式**：原生支持 Claude Code、Codex 与 Antigravity CLI，提供轮次步骤折叠、成果卡、提问刻度、选择卡片、`@` 引用项目文件、图片与长粘贴胶囊、模型 / 思考强度滑杆、排队与插队及像素小宠物，可随时切换终端视图。详见 [对话模式说明](docs/对话模式.md)。
- **终端与 Workspan**：自由嵌套分屏与跨窗格拖放、正常退出分屏快照恢复、进程内后台标签、Windows 随附 ConPTY + OpenConsole（改善 Codex 显示）、断行网页与文件链接直达、图片粘贴（`Ctrl+V` / `Alt+V`）及 Markdown / RaTeX 公式 / 离线语法高亮回答预览。

<a id="子代理"></a>
### 🔔 Hook 桥接、实时统计与子代理

- **Hook 桥接与子代理分屏**：在「设置 → Hook」管理 Claude Code、Codex、Kimi Code、Pi、Grok Build、OpenCode 与 Antigravity CLI 的本机回调、诊断与回调备份修复；支持本机 Claude Code / Codex 子代理自动分屏。移动或卸载程序前请先移除或修复指向旧程序的 Hook；托管 Codex 会在所选目录保留 `cli-manager-p-*.config.toml`。
- **实时统计与通知推送**：右栏显示当前会话 Token、上下文构成、工具调用与估算费用；底栏支持内置官方账号与 17 个第三方套餐/余额查询；支持桌面弹窗及钉钉、飞书、企业微信、Bark、Telegram、ntfy 等 11 种第三方 Hook 通知。

### 📜 会话历史、用量分析与 CLI 状态栏

- **历史与续聊**：统一索引 13 类本机 CLI / Agent 会话来源，支持全局搜索（`Ctrl+K`）、收藏与标签、变更 Diff 查看及 8 类 CLI 原生续聊。
- **用量看板与状态栏**：提供用量概览与请求日志、Token 构成、活跃热力图、24h 分布及 LiteLLM / OpenRouter 单价同步；内置 Claude Code（19 项）、Antigravity CLI（29 项）与 Codex（29 项）状态栏配置与 24 个方案槽。

### 🔄 供应商目录、故障转移中转与三级代理

- **供应商管理**：支持 Codex / Claude Code 供应商目录、通用配置（TOML / JSON）、最多 32 条 API 密钥（本机 DPAPI / 钥匙串加密）、CC Switch 数据库只读导入与全局配置预览应用。
- **中转队列与代理**：提供本机回环路由队列与自动故障转移（最多 8 家、重试与冷却探测）；三级代理覆盖全局、14 个 Agent 与项目级覆盖，支持 HTTP(S) 与 SOCKS5(H)。

### 🗂️ 项目管理、文件与 Git 工具

- **项目工作流**：支持多层级分组拖拽、批量启动、`Ctrl+P` 命令面板与三级命令模板，以及 Windows 资源管理器右键「在此处打开」。
- **文件与 Git**：内置文件树、多标签代码编辑、Markdown / 图片预览与拖入终端引用；Git 侧栏支持变更分组、中央只读 Diff 标签、单文件暂存、本地提交与提交历史浏览。

### 🧩 插件市场、主题商店与独立扩展

- **本地插件与市场**：支持 `.fdplug` 包与官方签名市场（`dark-hxx/CLI-Manager-plugins`），提供 Ed25519 验签、开发者信任与独立进程隔离。详见 [本地插件协议与示例](docs/本地插件.md)。
- **主题商店与独立插件**：内置 Claude 主题及 24 套原有配色，支持「工作台跟随主题」；手机跨端访问由独立插件 [Tap Code](examples/plugins/tap-code/README.md)（Windows x64）提供，桌面宠物由独立原生插件示例 [Mikan](examples/plugins/desktop-pet/README.md) 提供。

---

## 🛠️ 技术栈

- **应用框架**：Rust（edition 2024，工具链见 [rust-toolchain.toml](rust-toolchain.toml)）+ GPUI 0.3
- **终端与文档渲染**：`alacritty_terminal` + 本机 PTY（Windows 随附 ConPTY / OpenConsole）、`pulldown-cmark`、`RaTeX`、`syntect` & `two-face`
- **网络、校验与本地存储**：`tokio`、`hyper`、`reqwest`（rustls）、`ed25519-dalek`、本机 DPAPI / macOS Keychain 加密、`workspace.json`（v11）与 `usage-v1.sqlite` 增量缓存

---

## 🚀 快速开始

### 方式一：下载发行版

请在 [GPUI 正式版](https://github.com/dark-hxx/CLI-Manager/releases?q=gpui-v) 中选择 `gpui-v` 标签的 Windows x64 安装包或便携包；没有对应发行时可从本分支构建，请勿安装原版替代。见[更新记录](CHANGELOG.md)。

### 方式二：从源码运行

- **Windows x64**：安装 Rust（按 [rust-toolchain.toml](rust-toolchain.toml)）、MSVC 与 Windows SDK 后，在仓库根目录执行：

  ```powershell
  cargo run --locked
  ```

  调试产物为 `target\debug\cli-manager.exe`。安装 Python 3 与 NSIS 3 后，可执行 `.\scripts\package.ps1 -Profile dev` 构建带版本号的测试包。

- **macOS（Apple Silicon 本地开发预览，未公证）**：需 Rust、Xcode（含 Metal 工具链）与 Python 3（打包校验 Pi 扩展需 Node.js 22.6+）：

  ```bash
  CLI_MANAGER_HOME="$(mktemp -d)" cargo run --locked
  bash scripts/package-macos.sh
  ```

- **常用检查**：`cargo fmt --all -- --check`、`cargo check --workspace --locked`、`cargo test --workspace --locked`。

---

<a id="本地数据与卸载"></a>
## 💾 本地数据与卸载

- **数据目录**：Windows 默认保存于程序旁 `data/workspace.json`，macOS 预览版为 `~/Library/Application Support/CLI-Manager-GPUI`。两端均可通过环境变量 `CLI_MANAGER_HOME` 指定独立绝对路径；仅在未设置时兼容旧变量 `FARDOCK_HOME`（Windows DPAPI 与 macOS 钥匙串密文不互通，请勿共用同一目录）。
- **Windows 双版本共存**：原版和 GPUI 请安装到不同目录。GPUI 在系统中显示为「CLI-Manager (GPUI)」，自动识别有归属标记的旧 GPUI 目录。不需要卸载原版或重命名目录。若多个 GPUI 登记互相冲突，请先备份并核对路径，不要手动删除数据。
- **兼容与卸载**：工作区 v11 兼容读取 v1–v10 并自动保存旧版原文件；卸载默认保留数据（勾选删除会同步清除安装目录内的备份）。Windows 如需切回系统默认终端运行时，可在「设置 → 终端 → 终端行为」关闭「Windows 终端兼容修复」并重启应用。

---

## 🔑 默认快捷键

| 快捷键 | 功能 |
|---|---|
| `Ctrl+P` | 打开命令面板 |
| `Ctrl+K` | 打开会话历史 |
| `Ctrl+O` | 打开项目目录（终端聚焦时透传给 CLI） |
| `Ctrl+Shift+T` | 新建终端 |
| `Ctrl+W` | 关闭当前会话 |
| `Ctrl+Shift+D` | 分屏 / 取消分屏 |
| `Alt+←` / `Alt+→` | 切换标签（分屏时 `Alt+方向键` 优先切换焦点窗格，`Ctrl+Tab` 跨窗格循环） |
| `Ctrl+B` | 显示或隐藏侧栏 |
| `Ctrl+F` | 终端 / 文档内查找 |
| `Ctrl+Home` / `Ctrl+End` / `PageUp` / `PageDown` | 终端回滚导航 |
| `F11` | 终端全屏 |
| `Ctrl+,` / `Esc` | 打开设置 / 返回工作台 |

> 全部 21 项可编辑快捷键可在「设置 → 快捷键」中自定义（macOS 对应 `Cmd` / `Option`）。

---

## 📚 完整文档与能力边界

- **功能与设计**：[功能清单](docs/功能清单.md) · [对话模式](docs/对话模式.md) · [本地插件协议](docs/本地插件.md) · [GPUI 界面迁移与验收](docs/GPUI界面迁移与验收.md)
- **独立插件与开发**：[Tap Code 插件](examples/plugins/tap-code/README.md) · [Mikan 桌宠插件](examples/plugins/desktop-pet/README.md) · [插件 SDK](plugin-sdk/README.md) · [插件上架指南](plugin-store/README.md)
- **发布、验证与归属**：[更新记录](CHANGELOG.md) · [验证与限制](verification.md) · [桌面资源来源](assets/README.md) · [开发约定](AGENTS.md)

> **当前分支能力边界**：GPUI 主线聚焦原生本地工作流，未内置 SSH 主机管理、Git Worktree 向导、WebDAV 云同步、跨退出后台守护进程及内置 MCP / Skills 管理；手机跨端访问（Tap Code）与桌面宠物（Mikan）已拆分为独立插件。详细能力范围与已测边界请以 [功能清单](docs/功能清单.md) 与 [验证与限制](verification.md) 为准。

---

## 💬 交流讨论

<div align="center">
<table>
<tr>
<th align="center">作者个人微信</th>
<th align="center">CLI-Manager 微信群</th>
</tr>
<tr>
<td align="center">
  <img src="docs/img/wechat.jpg" height="280" alt="作者个人微信二维码" />
</td>
<td align="center">
  <img src="docs/img/wechat-group-qr.png" height="280" alt="CLI-Manager 微信群组二维码" />
</td>
</tr>
<tr>
<td align="center"><sub>添加好友时请备注 <code>cli-manager</code></sub></td>
<td align="center"><sub>欢迎加入交流</sub></td>
</tr>
</table>
</div>

---

## 🎉 致谢

本项目在 [LINUX DO](https://linux.do/) 社区推广，感谢 LINUX DO 社区对开源项目的支持与认可。

---

## 📄 许可证

CLI-Manager 采用双授权模式：

- **开源授权**：[AGPL-3.0-or-later](LICENSE)。公司和个人均可在遵守 AGPL 条款的前提下使用、研究、修改、分发或通过网络提供本项目。
- **商业授权**：如果需要闭源集成、闭源改造、用于不接受 AGPL 义务的内部产品化平台、商业分发，或以专有条款提供托管/服务化能力，需要单独取得商业授权。详见 [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md)。

Copyright © 2026 dark-hxx。详见 [NOTICE](NOTICE)。

正常使用未经修改的官方应用不需要商业授权；遵守 AGPL-3.0-or-later 的开源使用也不需要商业授权。

---

## ⭐ Star History

<p align="center">
  <a href="https://www.star-history.com/?repos=dark-hxx%2FCLI-Manager&type=date&legend=top-left">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&theme=dark&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
      <img alt="CLI-Manager Star History Chart" src="https://api.star-history.com/chart?repos=dark-hxx/CLI-Manager&type=date&legend=top-left&sealed_token=yMb1FSvSFz9fR9h9JP66BSxsU5qTaxdVJhvVj9VVFTP-2EXQ-dKINdBrzJmByEJ542IYvMXVQOvabZJv8JIEMUUosdPAKlbfQIQbuP9pnRvVtSogPwHzdw" />
    </picture>
  </a>
</p>

---

<div align="center">

**⭐ 如果这个项目对你有帮助，欢迎 Star 支持！**

[提交 Issue](https://github.com/dark-hxx/CLI-Manager/issues) • [贡献代码](https://github.com/dark-hxx/CLI-Manager/pulls) • [功能清单](docs/功能清单.md)

</div>
