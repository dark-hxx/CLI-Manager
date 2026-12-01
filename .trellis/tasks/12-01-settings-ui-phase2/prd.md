# PRD — 设置页 Linear / Raycast 视觉优化（第 2 期批次 1）

## 1. 背景与问题

在首期完成第 0 层全局视觉底座、6 个纯界面页面（通用、侧边栏、终端信息栏、快捷键、开发者、关于）及主题一致主按钮配色后，其余高使用频率页面仍保留旧式布局与嵌套卡片噪音：

1. **大块粗边框与嵌套 `<Card>` 堆叠**：`终端` 的分组分屏 / Shell / 背景子区块、`命令模板` 左右面板、`同步` 告警与云快照、`远程连接`（`bg-primary/5 border-primary/25` 蓝底外框）及 `历史会话` 卡片嵌套层级过深。
2. **网格塌陷与拉伸控件**：多处 `<SimpleGrid type="container">` 或 `<Group grow>` 导致全屏/宽屏与常规窗口下列分布不稳定，单个 `Select` / `Button` 被拉满整行或直接堆成单列。
3. **颜色拾取器与微缩预览样式不统一**：`终端` 页仍使用原生方框 `<TextInput type="color">`，`TerminalThemePresetGrid` 缺少缩略终端条预览，`同步` / `远程连接` 警告与配对框仍用硬编码 Tailwind 颜色类。

## 2. 本期范围（批次 1：5 页，仅前端界面与样式）

- **终端**（`ThemeSettingsPage.tsx`、`TerminalBackgroundSection.tsx`、`TerminalThemePresetGrid.tsx`、`terminal-appearance-preview.css`）
- **命令模板**（`TemplateSettingsPage.tsx`）
- **同步**（`SyncSettingsPage.tsx`）
- **远程连接**（`WebServerSettingsSection.tsx`、`WebDeviceSettingsSection.tsx`、`WebMobileAccess.tsx`）
- **历史会话**（`HistorySourceSettingsPage.tsx`）

## 3. 边界约束

- 零业务逻辑、Store 字段、IPC 调用、SQLite 迁移或 i18n 契约变更。
- 严格遵守 `src/styles/components/settings.css` 及所有 `.tsx` 文件物理行 `< 2000` 行约束。
- 保留全量已有测试契约（含 `terminalPaneMarker.test.mjs`、`colorSchemes.test.mjs`、`webPairingLifecycle.test.mjs`、`ccConnectRemoval.test.mjs`、`historySmartTitleIpc.test.mjs`、`systemFonts.test.mjs`）。
- 全宽流式自适应布局（不恢复固定 780px 居中窄列），明暗双主题与中英双语均可正常工作。
