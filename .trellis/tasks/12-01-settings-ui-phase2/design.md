# Design — 设置页第 2 期批次 1 改造方案

## 1. GitNexus 上游影响分析（动手前已验证）

全部 7 个待改组件均已运行 `node .gitnexus/run.cjs impact <symbol> --direction upstream --repo .`，结果均为 **`risk: "LOW"`**：
- `ThemeSettingsPage` (`impactedCount: 1`, `SettingsModal`)
- `TerminalBackgroundSection` (`impactedCount: 2`, `ThemeSettingsPage` → `SettingsModal`)
- `TemplateSettingsPage` (`impactedCount: 1`, `SettingsModal`)
- `SyncSettingsPage` (`impactedCount: 1`, `SettingsModal`)
- `WebServerSettingsSection` (`impactedCount: 2`, `RemoteConnectionsSettingsPage` → `SettingsModal`)
- `WebDeviceSettingsSection` (`impactedCount: 2`, `RemoteConnectionsSettingsPage` → `SettingsModal`)
- `HistorySourceSettingsPage` (`impactedCount: 1`, `SettingsModal`)

## 2. 新增共享 CSS 原语（`src/styles/components/settings.css`）

- `.settings-form-grid`：2 列响应式表单网格（`@container settings-page (max-width: 560px)` 自动单列）
- `.settings-pane-color-grid`：3 列状态标记颜色网格（`@container settings-page (max-width: 520px)` 自动单列）
- `.settings-card-grid`：`auto-fill` 响应式来源卡片网格（`minmax(min(100%, 360px), 1fr)`）
- `.settings-bg-controls-grid`：背景设置双栏布局（左侧参数、右侧九宫格对齐，`<=680px` 折行）
- `.settings-callout`：`warning` / `info` / `danger` 语义低噪提示条
- `.settings-flat-list` & `.settings-flat-list-row`：微边框分隔的轻量列表行容器
- `.settings-empty-box`：虚线柔和空状态盒
- `.settings-source-card`：历史来源网格卡片
- `.settings-disclosure-trigger`：展开收起头部统一 hover 触发区
- `.settings-terminal-mini-preview`：终端主题卡片顶部微型终端命令行预览条
- `.settings-terminal-palette-grid`：改用 `repeat(auto-fill, minmax(min(100%, 215px), 1fr))` 铺满行宽
- `.settings-template-layout` / `.settings-template-panel` / `.settings-template-panel-header` / `.settings-template-icon`：命令模板双栏统一面板样式

## 3. 各页核心重构与契约保护

- **终端**：颜色行迁入 `.settings-flat-list` + `.settings-color-swatch-input`；5 个行为 `<Select>` 放入 `.settings-form-grid`；批量分屏开关改用 `SettingsRow` + `.settings-subpanel`；Shell 列表与背景区去掉嵌套 `<Card>`；`TerminalThemePresetGrid` 增加微型终端预览条；完整保留 `PaneMarkerStylePreview` DOM/样式字符及 `TERMINAL_FONT_FALLBACK, normalizeTerminalFontPreference`。
- **命令模板**：左右 `<section>` 迁入 `.settings-template-panel`；头部统一微底线，图标缩为 `30×30`，命令输入/副标题使用等宽字体，作用域选择改用 `.settings-form-grid`。
- **同步**：顶部警告迁入 `.settings-callout[data-tone="warning"]`；备份模式用 `SettingsRow`；WebDAV 改用 `.settings-form-grid`；云端快照改用 `SettingsSection` + `.settings-flat-list`；修复「撤销最近恢复」按钮拉满整行问题。
- **远程连接**：`WebServerSettingsSection` 与 `WebDeviceSettingsSection` 移除 `border-primary/25 bg-primary/5` 蓝底卡片，迁移到 `SettingsSection`、`settings-form-grid`、`settings-disclosure-trigger` 与 `settings-callout`，完整保留 `pairingRefreshDelay` 逻辑；`WebMobileAccess` 规范二维码白底容器圆角与边框。
- **历史会话**：智能标题、目录备份与各 CLI 来源迁移至 `SettingsSection`、`.settings-form-grid`、`.settings-subpanel` 与 `.settings-card-grid` + `.settings-source-card`；完整保留 `Textarea` 及标题提示词保存逻辑。
