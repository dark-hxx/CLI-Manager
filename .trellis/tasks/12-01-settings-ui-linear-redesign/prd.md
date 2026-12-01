# 设置页 Linear / Raycast 极简精致风视觉与布局改版（首期）

## 目标与用户价值

将设置模态框及所有设置子页面的视觉底座升级为 **Linear / Raycast 极简精致风**：建立克制的中性灰白 / 深邃暗黑表面色阶、极细低噪边框、克制的选中态、舒适的居中阅读列宽、清晰的主次排版层级与统一控件精度；首期完成**第 0 层全局底座（全部 19 页自动生效）+ A 档 6 页纯前端界面精修**，在不触动后端 IPC、持久化 schema 与复杂业务流的前提下彻底消除当前设置页宽屏拉长、色块刺眼、卡片套娃与层级混乱的观感问题。

## 已确认的产品决策

- **独立 Trellis Task**：`12-01-settings-ui-linear-redesign`
- **视觉风格**：Linear / Raycast 极简精致风（高可读、低噪边框、克制强调色、精细控件尺寸）。
- **首期页面范围**：
  - **第 0 层全局壳层与视觉底座**：覆盖全部 19 个常规可见页（含 `SPONSORS_ENABLED` 时的第 20 页 `sponsors`）。
  - **A 档 6 页界面精修**：`general`（通用）、`sidebar`（侧边栏）、`terminal-status-bar`（终端信息栏）、`shortcuts`（快捷键）、`developer`（开发者）、`about`（关于）。
- **内容区列宽与对齐**：右侧内容区保持全宽流体填充（`clamp(24px, 3vw, 40px)` 响应式留白，无固定居中 `max-width` 截断），消除全屏下左右大片空白；调色板、侧面板皮肤与工具栏开关采用 `auto-fill` 自适应多列网格，随窗口宽度平滑扩展。同步更新 `.trellis/spec/frontend/settings-visual-contracts.md` 第 9 条。
- **导航分组与图标策略（方案 B：Raycast 低饱和微透色块）**：
  - 保持 `SETTINGS_TAB_ORDER` 现有顺序不变，划分为 5 个逻辑分组并增加侧栏顶部本地过滤框。
  - `settingsIconStyle === "refined"` 时，设置侧栏 `NavTile` 从 19 色实心高饱和圆角砖重构为**低饱和微透淡底 + 细描边 + 柔和主题自适应符号**；`settingsIconStyle === "classic"` 时呈现纯单色线性 Lucide 图标；首页图标（`src/shared/ui/homeIcons.tsx`）保持完全不变。

## 仓库事实与约束锚点

- **入口与宽度集合**：`src/features/settings/api/SettingsModal.tsx:90-115` 定义 `SETTINGS_TAB_ORDER`（19 个常规 Tab）与 `WIDE_SETTINGS_TABS`（`terminal-theme`、`shortcuts`、`templates`、`native-providers`、`extensions`、`model-pricing`、`ssh-hosts`、`proxy`、`statusline`）。
- **列宽属性未落地样式**：`src/features/settings/components/SettingsLayout.tsx:65` 与 `src/features/settings/components/SettingsTopBar.tsx:32` 已输出 `data-width="standard" | "wide"`，但 `src/styles/components/settings.css:111` 未限定 `max-width`。
- **表面层级与文字对比度**：
  - `src/styles/components/settings.css:3-45` 中浅色模式 `--settings-nav-bg`（35% 灰）亮于 `--settings-canvas`（72% 灰），且 `--settings-selected` 将高饱和 `--primary` 混入整卡（`10%` 淡底 + `52%` 亮边）。
  - `src/styles/themes.css:474-484` 中 `--on-surface-variant` 混入 18% `--text-primary`，削弱说明文案与主标题层次。
  - `src/shared/ui/MantineThemeProvider.tsx:101-107` 中 `fontSizes.sm`（`uiFontSize + 1`）与 `--settings-font` 存在字号偏差。
- **`SimpleGrid` 网格塌陷根因**：`src/features/settings/components/SettingsThemeProvider.tsx:17` 全局为 `SimpleGrid` 启用 `type="container"`，而 `src/features/settings/components/pages/SidebarSettingsPage.tsx:313,404,680` 使用 `cols={{ base: 1, sm: 2 }}`（Mantine 容器 `sm` = `48em` ≈ `768px`），导致常规窗口内容宽度（约 `700px`）下 2 列网格全部静默塌陷为单列大横条。
- **契约与测试兼容**：
  - `scripts/settingsPresentation.test.mjs:43,93-115` 测试会直接传 `{ id, label, icon }`（不传新字段）调用 `SettingsLayout`，且强断言 `SETTINGS_TAB_ORDER` 中 `hooks` → `statusline` → `sidebar` 顺序和 `command-suggestions` 不在可见列表。因此任何导航分组字段必须为**可选**且不改变 `SETTINGS_TAB_ORDER`。
  - Mantine Portal 与 Radix Dialog 必须继续携带 `settings-scope` 隔离与 Focus / Escape 所有权（由 `scripts/settingsDialog.test.mjs`、`scripts/settingsFocus.test.mjs` 等 8 个脚本校验）。
- **关于页按钮对比度隐患**：`src/features/settings/components/AboutSection.tsx:297,307` 在暗色主题（如 `rose-moon`、`code-midnight`、`nord-frost`）下存在 `bg-accent text-white` 与 `--on-primary` 不一致问题，需在本次卡片精修中一并改为 `var(--on-primary)`。

## 需求列表（R1–R8）

- **R1 · 表面色阶、边框、选中态与字体层级重做**：重构 `src/styles/components/settings.css`、`src/styles/themes.css` 与 `src/shared/ui/MantineThemeProvider.tsx` 中的浅/深 5 级表面色阶、3 级极细边框、微投影、克制选中态（neutral 微抬升 + 细描边/窄指示条）及 `fontSizes` 字号对齐，适配全套 12 套浅色与 12 套深色调色板。
- **R2 · 全宽流式布局与自适应网格**：恢复右侧面板全宽铺满（`clamp(24px, 3vw, 40px)` 水平内边距），补齐顶栏底部分隔微线、紧凑视口（`<760px`）响应式对齐，并防止分段控件标签误换行。
- **R3 · 5 分组导航、侧栏过滤与方案 B 图标**：
  - 在不改动 `SETTINGS_TAB_ORDER` 的前提下为 `SettingsNavTab` 增加可选 `group` 元信息，于 `SettingsNav` 渲染 5 个轻量分组标题（基础偏好 / AI 与扩展 / 连接与数据 / 工作区与集成 / 系统）和顶部本地快速过滤输入框（支持清空与空搜索提示，保留 `onTabChange` 未保存拦截）。
  - 改造 `src/features/settings/components/SettingsIcons.tsx` 的 `NavTile` 为方案 B（低饱和微透淡底 + 细描边 + 明暗双主题高对比柔和符号，`classic` 模式保留单色线性 Lucide 图标）。
- **R4 · 通用原语与响应式网格补齐**：统一 `SettingsSection` / `SettingsRow`（含对齐图标、折叠卡片态、行内控件宽度规范），并在 `settings.css` 新增纯 CSS 容器响应式网格与轻量列表类（`.settings-choice-grid`、`.settings-toggle-grid`、`.settings-sortable-list`），取代失效的 `SimpleGrid cols={{ base: 1, sm: 2 }}`。
- **R5 · `general` 通用设置页精修**：
  - 将 `GeneralSettingsPage.tsx` 的 12 套浅/深色主题选择升级为**微缩界面预览卡**（侧栏 + 画布 + 文本条 + 主色点，去掉大块淡蓝填充，保留高对比勾选徽章）。
  - 将界面字体大小（Slider 限制舒适宽度与数字框成行对齐）与字体颜色（色块预览胶囊 + Hex 输入 + 重置按钮 + 对比度提示）收拢为紧凑控件组；统一 `DataStorageSection.tsx` 与 `PerformanceSettingsSection.tsx` 表面容器为 `SettingsSection` 体系。
- **R6 · `sidebar` 与 `terminal-status-bar` 精修**：
  - `SidebarSettingsPage.tsx`：移除 `精简模式` 的双层嵌套蓝框卡片并归入标准 `SettingsRow`；`舒适 / 紧凑` 改为 2 列并排选择卡；`侧面板皮肤` 保持 2 列微缩预览；`终端工具栏` 10 项开关改为 `.settings-toggle-grid` 2 列紧凑网格；统一统计卡片与系统资源卡片的轻量化可排序列表行样式。
  - `TerminalStatusBarSettingsPage.tsx`：复用轻量化可排序列表行样式，对齐组内排版与徽章质感。
- **R7 · `shortcuts`、`developer`、`about` 精修**：
  - `ShortcutSettingsPage.tsx`：将顶部 4 个零碎单控 Section 收拢为清晰的分组 `SettingsSection`（`SettingsRow` 排布 + 分段按钮），将下方快捷键绑定列表改为分组内扁平分隔行并优化 `Kbd` 键帽立体感与录制/冲突态表现。
  - `DeveloperSettingsPage.tsx`：统一每行前置图标徽章容器与 Linux 图形诊断代码块风格。
  - `AboutSection.tsx`：重构头部信息卡、版本与更新卡、项目资源 2 列外链卡及作者信息卡为统一极简分组语言，修正 `--on-primary` 按钮对比度并保留全部更新状态机逻辑。
- **R8 · 国际化、契约同步与回归守护**：
  - 导航分组名、侧栏搜索占位符/空状态提示等新增文案同步维护于 `src/shared/i18n/messages/settings.zh-CN.ts` 与 `settings.en-US.ts`。
  - 更新 `.trellis/spec/frontend/settings-visual-contracts.md`（同步居中列宽与方案 B 侧栏图标契约），并按 `AGENTS.md` 更新 `CHANGELOG.md` 与 `docs/功能清单.md`。

## 页面分层总览（首期范围内外对照）

- **第 0 层全局底座（所有 19 页自动继承新视觉语言）**：`settings.css`、`themes.css`、`MantineThemeProvider.tsx`、`SettingsLayout.tsx`、`SettingsTopBar.tsx`、`SettingsNav.tsx`、`SettingsPrimitives.tsx`、`SettingsThemeProvider.tsx`、`SettingsIcons.tsx`、`SettingsModal.tsx`。
- **A 档 · 首期精修（6 页）**：`general`、`sidebar`、`terminal-status-bar`、`shortcuts`、`developer`、`about`。
- **首期范围外（保持页面结构与业务逻辑不动，仅通过第 0 层自动换肤）**：
  - B 档：`terminal-theme`（`ThemeSettingsPage.tsx` 等 4 文件）
  - C 档（近期已专项改版）：`hooks`、`proxy`
  - D 档（强业务逻辑 / CRUD / 独立编辑器，留待二期）：`native-providers`、`extensions`、`ssh-hosts`、`statusline`、`sync`、`history-sources`、`model-pricing`、`templates`、`cc-connect`、`desktop-pet`
  - 不涉及 Rust 后端代码、IPC 契约、SQLite 表结构、`settingsStore` 持久化 schema 或首页图标改造。

## 验收标准（AC1–AC8）

- **AC1（列宽与对齐）**：桌面与全屏窗口下右侧内容与顶栏自然铺满面板无大片左右空洞，`<760px` 窄屏自动隐藏侧栏并展示紧凑下拉导航，分段控件与开关行无横向溢出或意外折行。
- **AC2（色彩与主题全覆盖）**：浅色与深色全部 24 套调色板下，导航 / 画布 / 分组卡片 / 凹槽子面层次分明，选中态不再整卡染成高饱和浅蓝，说明文本主次清楚。
- **AC3（导航分组与方案 B 图标）**：左侧导航呈现 5 个分组且维持 `SETTINGS_TAB_ORDER` 顺序；搜索框可按中英文过滤标签并展示空态；开启 `refined` 时 19 项图标呈低饱和微透色块，关闭后切回纯单色线性图标，首页图标无变化。
- **AC4（2 列网格不塌陷）**：常规桌面窗口下，侧栏页面的「舒适/紧凑」、「侧面板皮肤」、「终端工具栏」均稳定呈现 2 列布局，窄容器自动回退 1 列。
- **AC5（A 档 6 页功能等价）**：通用页语言/主题/配色/字体/字号/字色/数据目录迁移、侧栏拖拽排序与开关、终端信息栏拖拽与开关、快捷键录键/冲突/重置、开发者开关与重启提示、关于页检查更新与外链跳转全部原有功能正常。
- **AC6（国际化与持久化格式）**：`zh-CN` 与 `en-US` 切换后所有新增导航分组、搜索框与页面文案均正确翻译，无硬编码文本；时间显示维持 24 小时制。
- **AC7（契约与测试全绿）**：8 个设置测试脚本（`settingsDialog`、`settingsFocus`、`settingsPresentation`、`extensionsSettingsLayout`、`extensionsMcpSaving`、`nativeProviderCatalogSelection`、`defaultThemeSettings`、`workspaceBackgroundLayout`）、`npx tsc --noEmit`、`npm run check:architecture -- --strict` 与 `npm run build` 全部通过（0 新增超限文件）。
- **AC8（变更记录与文档同步）**：`.trellis/spec/frontend/settings-visual-contracts.md`、`CHANGELOG.md` 与 `docs/功能清单.md` 已同步更新且与实现一致。
