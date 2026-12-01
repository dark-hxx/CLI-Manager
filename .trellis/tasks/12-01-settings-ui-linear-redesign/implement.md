# 实施计划：设置页 Linear / Raycast 极简精致风视觉与布局改版（首期）

## Phase 0 · 前置图谱影响评估（编码前必跑）

按 `AGENTS.md` GitNexus 规范，对即将改动或调整 Props/样式的共用符号执行影响面分析（严禁先改后查）：

1. 运行 `impact` 检查以下符号的上游调用与回归风险：
   - `SettingsLayout`、`SettingsNav`、`SettingsTopBar`
   - `SettingsSection`、`SettingsRow`
   - `SETTINGS_NAV_ICONS`、`SettingsGlyph`
   - `AppMantineThemeProvider`
2. 确认所有受影响调用方均在 `src/features/settings/` 或 `scripts/settings*.test.mjs` 可验证范围内；若返回 `UNKNOWN`，补跑文本 grep 确认引用。

## Phase 1 · 第 0 层全局底座与壳层（全部 19 页受益）

1. **色彩与字体对齐**：
   - 编辑 `src/styles/themes.css`：优化浅色 `--on-surface-variant` 混色比，拉清标题与副文案对比度。
   - 编辑 `src/shared/ui/MantineThemeProvider.tsx`：对齐 `fontSizes.sm` 与 `uiFontSize`、`fontSizes.xs` 与元数据字号。
2. **设置域视觉 Token、列宽与响应式网格样式**：
   - 编辑 `src/styles/components/settings.css`：
     - 重写 `.settings-scope` 与 `[data-theme="dark"] .settings-scope` 5 级表面 Token、3 级低噪边框、克制选中态与轻卡片投影。
     - 为 `.settings-topbar-inner[data-width="standard"|"wide"]` 与 `.settings-page[data-width="standard"|"wide"]` 添加 `max-width: 780px` / `1040px` 与 `margin-inline: auto`。
     - 精修顶栏滚动分隔、关闭按钮、输入框/按钮/Switch/SegmentedControl/Slider 精度。
     - 补齐 5 分组侧栏与搜索过滤框样式（`.settings-nav-group`、`.settings-nav-search`、`.settings-nav-empty`）。
     - 补齐容器响应式网格与轻量化可排序行样式（`.settings-choice-grid`、`.settings-toggle-grid`、`.settings-palette-grid`、`.settings-sortable-list`、`.settings-sortable-row`、`.settings-row-icon-badge`）。
3. **方案 B 侧栏图标（`NavTile`）**：
   - 编辑 `src/features/settings/components/SettingsIcons.tsx`：重构 `NavTile` 为低饱和微透底 + 细描边 + 自适应柔和符号（使用 `--nav-tile-color` 与 `currentColor`），修复硬编码 `#fff`/`#D46A81` 内部元素；保留 `SETTINGS_STRUCTURE_GLYPHS`、`SettingsGlyph` 与 `homeIcons.tsx` 逻辑不变。
4. **导航分组、过滤与壳层微调**：
   - 编辑 `src/shared/i18n/messages/settings.zh-CN.ts` 与 `settings.en-US.ts`：新增 5 个导航分组名及侧栏搜索框/空状态文案。
   - 编辑 `src/features/settings/components/SettingsNav.tsx`：支持可选 `group` / `keywords` 分组渲染与本地过滤（未传 `group` 时兼容平铺渲染，保障 `settingsPresentation.test.mjs` 通过）。
   - 编辑 `src/features/settings/components/SettingsLayout.tsx`、`SettingsTopBar.tsx`、`SettingsPrimitives.tsx`：透传可选 `group`/`keywords`（同步小屏 Select 分组数据结构）、完善顶栏与 `SettingsSection` / `SettingsRow` 对齐细节。
   - 编辑 `src/features/settings/api/SettingsModal.tsx`：为 `SETTINGS_TAB_CONFIG` 附加 5 个逻辑分组归属并映射传递给 `SettingsLayout`（严格不改变 `SETTINGS_TAB_ORDER` 顺序）。
5. **Phase 1 定向检查**：
   - 运行 `node --test scripts/settingsDialog.test.mjs scripts/settingsFocus.test.mjs scripts/settingsPresentation.test.mjs` 与 `npx tsc --noEmit`。

## Phase 2 · A 档 6 页界面精修（零业务逻辑改动）

1. **Batch 2A · 通用页（`general`）**：
   - 编辑 `src/features/settings/components/pages/GeneralSettingsPage.tsx`：
     - 将 `PaletteCard` 重构为微缩界面预览卡（`.settings-palette-card`），保持 `LIGHT_PALETTE_OPTIONS` / `DARK_PALETTE_OPTIONS` 数据与选择逻辑不变。
     - 将字体大小（`Slider` + `NumberInput`）与字体颜色（拾色器胶囊 + Hex + 恢复按钮 + 对比度提示）收拢为标准紧凑 `SettingsRow` / 控件组。
   - 编辑 `src/features/settings/components/pages/DataStorageSection.tsx` 与 `PerformanceSettingsSection.tsx`：统一迁入 `SettingsSection` 容器规范，保留数据目录检测与迁移弹框全部分支逻辑。
2. **Batch 2B · 侧边栏与终端信息栏（`sidebar` & `terminal-status-bar`）**：
   - 编辑 `src/features/settings/components/pages/SidebarSettingsPage.tsx`：
     - 移除 `精简模式` 的蓝框嵌套 `Card`，改回分组内标准 `SettingsRow`。
     - 将「舒适 / 紧凑」与「侧面板皮肤」改为 `.settings-choice-grid` 2 列紧凑选择卡。
     - 将「实时统计卡片」与「系统资源监控卡片」替换为 `.settings-sortable-list` 轻量排序行。
     - 将「终端工具栏」10 项开关改为 `.settings-toggle-grid` 2 列网格。
   - 编辑 `src/features/settings/components/pages/TerminalStatusBarSettingsPage.tsx`：同步采用 `.settings-sortable-list` 轻量排序行与统一组内排版。
3. **Batch 2C · 快捷键、开发者与关于（`shortcuts` & `developer` & `about`）**：
   - 编辑 `src/features/settings/components/pages/ShortcutSettingsPage.tsx`：合并零碎单行 Section，重构按键绑定列表为分组内扁平分隔行 + 精致 `Kbd` 键帽，保留录制、冲突检测与重置逻辑。
   - 编辑 `src/features/settings/components/pages/DeveloperSettingsPage.tsx`：为行前置图标添加统一 `.settings-row-icon-badge`，优化 Linux 图形诊断卡片层次，保留平台兼容与重启弹窗逻辑。
   - 编辑 `src/features/settings/components/AboutSection.tsx`：按 Linear / Raycast 分组卡规范重构头部信息、更新卡片、资源 2 列外链与作者卡，修正暗色下 `--on-primary` 按钮对比度，保留更新下载/安装/AUR/Portable 全部分支。

## Phase 3 · 契约更新、变更记录与全量验证

1. **契约与变更记录**：
   - 更新 `.trellis/spec/frontend/settings-visual-contracts.md`（更新第 9 条居中阅读列宽契约与第 14 条方案 B 侧栏 `NavTile` 说明）。
   - 更新 `CHANGELOG.md`（写入用户指定版本号或 `TEMP`）与 `docs/功能清单.md`（在设置与外观相关板块准确记录改版）。
2. **必跑验证门禁（全部改动完成后执行）**：
   - 定向设置测试全套：
     `node --test scripts/settingsDialog.test.mjs scripts/settingsFocus.test.mjs scripts/settingsPresentation.test.mjs scripts/extensionsSettingsLayout.test.mjs scripts/extensionsMcpSaving.test.mjs scripts/nativeProviderCatalogSelection.test.mjs scripts/defaultThemeSettings.test.mjs scripts/workspaceBackgroundLayout.test.mjs`
   - 类型检查：`npx tsc --noEmit`
   - 架构红线检查：`npm run check:architecture -- --strict`
   - 前端生产构建：`npm run build`
   - 变更图谱扫描：`node .gitnexus/run.cjs detect-changes --scope all --repo .`（或 MCP `detect_changes`）
3. **Trellis 收尾提示**：提醒用户桌面端人工视觉核对（Light/Dark 多套色盘、`zh-CN`/`en-US` 切换、1200×800 / 900×600 / 350×600 视口、13/18px 字号、焦点遍历与 Esc），并在确认后归档 task 与记录 journal。
