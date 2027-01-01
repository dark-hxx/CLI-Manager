# CLI-Manager 桌面资源

## Windows 终端运行时

`conpty/{x64,x86,arm64}` 各含同一发行包中的 `conpty.dll` 和 `OpenConsole.exe`。来源为 [Microsoft.Windows.Console.ConPTY 1.24.260512001](https://www.nuget.org/packages/Microsoft.Windows.Console.ConPTY/1.24.260512001)（[MIT 许可](https://github.com/microsoft/terminal/blob/v1.24.11321.0/LICENSE)），与主分支 `f7dcaa76` 的 `src-tauri/resources/conpty` 一致。Windows 构建只嵌入目标架构的两个文件，许可由 [THIRD-PARTY.txt](THIRD-PARTY.txt) 随包分发。

升级时从 [Windows Terminal 发布页](https://github.com/microsoft/terminal/releases/tag/v1.24.11321.0) 核对官方 nupkg（此版 SHA-256 为 `3c66a99d38b5c2ac4c7552b7632cbbef23a1911aca5e20370109eb555a15d077`），成对替换，检查微软签名，同步修改 [运行时目录版本](../src/platform/windows/conpty.rs) 和许可说明。运行 `cargo test --locked conpty` 并复测 Codex 回滚。

## 图标

资源基线为本仓库 `master` 的 `ef10c4a7`。保留原版 `NOTICE` 对 CLI-Manager 的归属说明：Copyright © 2026 dark-hxx，公开源码按 AGPL-3.0-or-later 提供，另有商业许可。第三方图标的[许可与来源](THIRD-PARTY.txt)随 Windows 许可清单分发。

- `app.ico`、`app-32.png`、`app-128.png` 分别原样取自 `src-tauri/icons/icon.ico`、`src/assets/app-icon-32.png`、`src-tauri/icons/128x128.png`。Windows EXE 和 NSIS 用 ICO；标题栏与关于页分别用两种 PNG。
- `catalog.rs`、`symbols.rs` 为静态生成的图标数据。按 `src/shared/ui/refinedSymbols.tsx`、`homeIcons.tsx`、`terminalActionIcons.tsx`、`projectTreeIcons.tsx`、`ListClockIcon.tsx`、`SettingsIcons.tsx` 及 `src/styles/components/refined-symbols.css` 导出 SVG 和明暗色。V7 符号保留原图的分层、透明度和偶奇填充；`v7/usage`、`v7/settings`、`v7/new` 为本仓库自绘，重新导出时不要覆盖。项目树目录按 GPUI 的可选强调色预计算渐变。包含 `CliCat.tsx` 的静态轮廓、`src/assets/shell` 和历史头像。
- 经典及品牌图按 `master` 的 `package-lock.json` 使用 `lucide-react` 0.577.0、`@lobehub/icons` 5.10.1。按 `CliToolIcon.tsx`、`VendorIcon.tsx` 选择 Color / Mono 组件，使用 React `renderToStaticMarkup` 导出。单色 SVG 由 GPUI 遮罩着色，多色图走 `img`。远程主机的系统图标（`os/`）取自 Simple Icons 15.22.0，Windows 图标为自绘四格。项目标记还包括 `nodeAppearance.ts` 的三个品牌 SVG 与 Lucide Heart；工作树轮廓来自 `WorktreeIcon.tsx`。
- `material.rs` 是从 `@baybreezy/file-extension-icon` 0.0.5 的 Material 文件名、后缀和目录映射生成的有序静态表。用 `getMaterialFileIcon` 和 `getMaterialFolderIcon` 的两种展开状态解码 SVG，保留原始 viewBox，缺失时由原始宽高补齐，统一为 48 像素画布。文件与 Git 共用，状态徽标另画。

上述生成数据按键排序，编译时直接嵌入，不从工作目录读取，也不需要 Node 或 `master` 分支参与构建。更新后运行 `cargo test --locked artwork::tests`，检查索引、非空像素和 GPUI 解码。

## 附带插件

`plugins/` 下的 `.fdplug` 编译时嵌入主程序，由 [bundled.rs](../src/plugins/bundled.rs) 在首次启动时安装。主题源码在独立的[插件仓库](https://github.com/dark-hxx/CLI-Manager-plugins/tree/main/plugins)，局域网远程源码在 [examples/plugins/clim-remote](../examples/plugins/clim-remote)。内置主题的清单还会在插件登记读完之前直接使用，作为所选主题不可用时的后备。

| 插件 | 版本 | SHA-256 |
| --- | --- | --- |
| `cli-manager.themes` 内置主题 | 1.0.0 | `a2da4659a41407054216422bf31e727987b150f47428b706d17765e7841e24c1` |
| `fardock.clim-remote` 局域网远程（仅 Windows x64，默认停用） | 0.1.10 | `63be70a0b711ed6ef31f26286be3419fa6cc725bd3d0d430bdd8dfc3070de766` |

主题的打包结果是确定的，可用同一份源码复核。更新时在插件仓库改好并提高版本号，重新打包后覆盖这里的文件，再同步 `bundled.rs` 与上表：

```bash
python plugin-sdk/plugin.py pack <插件仓库>/plugins/cli-manager.themes --output target/bundled
```

版本号不变时，已安装的用户收不到更新。

局域网远程是原生程序，改了源码后要提高 `Cargo.toml`、`Cargo.lock`、`plugin.json` 三处版本号，重新打包覆盖，再同步 `bundled.rs` 与上表；测试会检查内嵌版本与源码版本一致。打包时用 `CARGO_ENCODED_RUSTFLAGS` 的 `--remap-path-prefix` 去掉本机用户目录、Cargo 目录和仓库路径，并检查程序里没有残留。它的依赖许可由 [notices.py](../packaging/notices.py) 一并收集。

```bash
python plugin-sdk/plugin.py pack examples/plugins/clim-remote --output target/bundled
```

## 像素小宠物

[paint.rs](../src/conversation/pet/paint.rs) 与 [bee.rs](../src/conversation/pet/bee.rs) 中的点阵由 [Tap Code](https://github.com/tapaixx/tapcode) `app/assets/mascots` 的 SVG 逐格转换。其中 Antigravity 的蜂后原样取自 Antigravity CLI 自带的图案，属于 Google，不在 Tap Code 的许可范围内。动作规则与平滑绘制（[motion.rs](../src/conversation/pet/motion.rs)、`paint.rs`）移植自 Red Code 桌面版，由其作者提供。许可与商标说明见 [THIRD-PARTY.txt](THIRD-PARTY.txt)。
