# 技术设计：设置页 Linear / Raycast 极简精致风视觉与布局改版（首期）

## 1. 视觉 Token 与 5 级表面阶梯（`settings.css` + `themes.css` + `MantineThemeProvider.tsx`）

### 1.1 表面层级校正（`.settings-scope`）

当前浅色模式下 `--settings-nav-bg`（35% 灰）亮于 `--settings-canvas`（72% 灰），卡片几乎零投影且与背景分隔生硬。改版后建立清晰且克制的 Linear / Raycast 层级关系：

- **Light 模式（`.settings-scope`）**：
  - `--settings-nav-bg`：温和浅灰（`color-mix(in srgb, var(--bg-tertiary) 48%, var(--surface-container-low) 52%)`），在 `apple-pure` 等纯白主题下呈柔和 `#f4f4f6` 级导航栏底，在 `warm-paper` / `rose-dawn` 下保留自然纸感。
  - `--settings-canvas`：柔和净白/浅画布（`color-mix(in srgb, var(--bg-secondary) 55%, var(--surface-container-lowest) 45%)`），明显亮于左侧导航并略低于卡片。
  - `--settings-group-bg`：`var(--surface-container-lowest)`（卡片纯白浮起）。
  - `--settings-subsurface`：微凹子表面（`color-mix(in srgb, var(--bg-secondary) 70%, var(--surface-container-lowest) 30%)`），用于代码块、提示条、嵌套配置槽。
  - `--settings-control-bg`：`var(--surface-container-lowest)`；`--settings-field-bg`：`var(--surface-container-lowest)`。
  - **边框（3 级低噪细线）**：
    - `--settings-card-border: color-mix(in srgb, var(--on-surface) 8%, transparent)`
    - `--settings-divider: color-mix(in srgb, var(--on-surface) 6%, transparent)`
    - `--settings-line: color-mix(in srgb, var(--on-surface) 13%, transparent)`
  - **卡片微投影**：`--settings-card-shadow: 0 1px 2px color-mix(in srgb, black 4%, transparent), 0 0 0 1px var(--settings-card-border)`（仅外层分组卡片轻度应用，内部行不叠阴影）。
  - **克制选中态（去“大块婴儿蓝”）**：
    - `--settings-selected: color-mix(in srgb, var(--on-surface) 4.5%, var(--settings-group-bg))`（列表/选择卡选中改用柔和中性微亮 + 极细主色/高对比边框 + 角落勾选标记或左侧 3px 指示条，不再整卡铺 10% 亮蓝）。
    - `--settings-nav-selected: color-mix(in srgb, var(--on-surface) 7%, transparent)`（导航选中为高级深浅灰胶囊，文字深色加粗，必要时左侧 2.5px 主色竖线点缀）。
    - `--settings-selected-line: color-mix(in srgb, var(--primary) 55%, var(--settings-line))`

- **Dark 模式（`[data-theme="dark"] .settings-scope`）**：
  - `--settings-nav-bg`：`color-mix(in srgb, var(--on-surface) 2%, var(--surface))`（深邃侧栏）
  - `--settings-canvas`：`var(--surface)`（主画布）
  - `--settings-group-bg`：`color-mix(in srgb, var(--on-surface) 4.8%, var(--surface))`（清澈分组卡片层）
  - `--settings-subsurface`：`color-mix(in srgb, var(--on-surface) 2.5%, var(--surface))`
  - `--settings-control-bg`：`color-mix(in srgb, var(--on-surface) 7%, var(--surface))`
  - `--settings-field-bg`：`color-mix(in srgb, var(--surface) 92%, black 8%)`
  - 边框透明阶梯：`card-border 9%` / `divider 6.5%` / `line 14%`，`--settings-card-shadow: 0 1px 3px color-mix(in srgb, black 22%, transparent)`。
  - `--settings-selected: color-mix(in srgb, var(--on-surface) 7%, var(--settings-group-bg))`；`--settings-nav-selected: color-mix(in srgb, var(--on-surface) 9%, transparent)`。

### 1.2 文字主次对比度与 Mantine 字号对齐

- **`src/styles/themes.css:478`**：浅色全局 `--on-surface-variant` 当前混入 18% `--text-primary`（导致说明文字发黑、与标题拉不开层次）。调整为 `color-mix(in srgb, var(--text-secondary) 42%, var(--text-muted) 58%)`（保持所有浅色主题仍满足 WCAG 可读性，同时明确区隔标题与副文案）。
- **`src/shared/ui/MantineThemeProvider.tsx:101-107`**：将 `fontSizes.sm` 与 `--settings-font` 对齐为 `${uiFontSize}px`（`xs` 为 `${Math.max(11, uiFontSize - 1)}px`，避免 13px 默认配置下 Mantine `Text size="sm"` 变成 14px 而自定义行标签却是 13px 的视觉错位；保持 `uiFontSize` = 13/18px 时同比例缩放）。
- **基础控件微调（`.settings-scope`）**：
  - `.settings-input` / `.settings-button`：高度收紧到 `max(32px, calc(var(--settings-font) + 18px))`，圆角 `7px`；聚焦态使用 `border-color: var(--primary)` + 柔和 `box-shadow: 0 0 0 2px color-mix(in srgb, var(--primary) 16%, transparent)`。
  - `.settings-switch-track`：在未选中态使用更柔和的 `color-mix(in srgb, var(--on-surface) 14%, transparent)` 与清晰的白色/亮色滑钮，保持开关对齐。
  - `.settings-segmented`：内嵌轻薄轨道 + 纯净滑块，消除重边框感。

## 2. 全宽流式布局、顶栏对齐与容器响应式策略

### 2.1 全宽流体填充与顶栏对齐（`SettingsLayout.tsx` + `SettingsTopBar.tsx` + `settings.css`）

- 顶栏 `.settings-topbar` 保持全宽吸顶背景 + 滚动分隔微线（`border-bottom: 1px solid var(--settings-divider)`），`.settings-topbar-inner` 与 `.settings-page` 自然铺满右侧面板（水平留白 `clamp(24px, 3vw, 40px)`），消除全屏下左右大片空洞；右上角关闭按钮紧贴顶栏右上角。
- 控件防挤压：`.settings-segmented-label` 设为 `white-space: nowrap`（仅 `<420px` 窄容器允许折行），`.settings-row-control:has(> .settings-segmented)` 设为 `flex: 0 0 auto;`，避免「跟随系统」等选项换行。
- 在 `<760px` 小窗口下侧栏隐藏，显示全宽 `.settings-mobile-nav` 与 16px 左右内边距。

### 2.2 消灭 `SimpleGrid type="container"` 塌陷并适配全屏

- 原因：`SettingsThemeProvider.tsx:17` 配置 `SimpleGrid.extend({ defaultProps: { type: "container" } })`，而 Mantine `sm` 默认对应 `48em`（`768px`），导致常规窗口内容净宽不足 `768px` 时 `cols={{ base: 1, sm: 2 }}` 永远塌陷成 1 列。
- 方案：在 `settings.css` 引入自适应 `auto-fill` 与 `@container settings-page` 标准网格类：
  - `.settings-choice-grid`：2 列并排（用于“舒适/紧凑”及关于页 2 张资源外链卡，在 `@container settings-page (max-width: 520px)` 下切为 1 列）。
  - `.settings-skin-grid`：`repeat(auto-fill, minmax(min(100%, 280px), 1fr))`（用于 6 套侧面板皮肤，常规窗口 2 列、全屏自动排成 3–4 列）。
  - `.settings-toggle-grid`：`repeat(auto-fill, minmax(min(100%, 240px), 1fr))`（用于终端工具栏 10 项开关，常规窗口 2–3 列、全屏自动扩成 4–5 列）。
  - `.settings-palette-grid`：`repeat(auto-fill, minmax(min(100%, 220px), 1fr))`（常规窗口 3 列、全屏自动扩成 5–6 列铺满；`.settings-terminal-palette-grid` 保持原有覆盖）。

## 3. 左侧导航分组、本地过滤与方案 B 图标

### 3.1 导航分组（不改变 `SETTINGS_TAB_ORDER`）

在 `SettingsModal.tsx` 与 `SettingsNav.tsx` 中为 `SettingsNavTab<T>` 增加**可选**字段 `group?: SettingsNavGroup`（保持 `scripts/settingsPresentation.test.mjs:43` 无 `group` 调用完全兼容）。按当前 `SETTINGS_TAB_ORDER` 的顺序自然切分为 5 组：

| 分组 key | 中文 / 英文分组标题 | 包含 Tab ID（保持原顺序） |
|---|---|---|
| `preferences` | 基础偏好 / Preferences | `general`, `terminal-theme`, `shortcuts`, `templates` |
| `aiExtensions` | AI 与扩展 / AI & Extensions | `native-providers`, `extensions`, `model-pricing` |
| `connectionsData` | 连接与数据 / Connections & Data | `cc-connect`, `ssh-hosts`, `proxy`, `sync`, `history-sources` |
| `workspace` | 工作区与集成 / Workspace | `hooks`, `statusline`, `sidebar`, `terminal-status-bar`, `desktop-pet` |
| `system` | 系统 / System | `developer`, (`sponsors`), `about` |

### 3.2 侧栏快速过滤框

- 在 `SettingsNav.tsx` 标题下方、`nav.settings-nav-list` 上方放置紧凑单行过滤输入（`30px` 高度，自带搜索图标与一键清除按钮）。
- 按 `tab.label`（及可选关键词如 `tab.keywords` / `id`）进行不区分大小写的本地子串过滤；有搜索词时隐藏空分组标题；无匹配时显示简洁空状态。
- 选中导航项仍通过受保护的 `onChange(tab.id)`（即 `handleTabChange`），确保 MCP 未保存离开弹窗拦截不被绕过；小屏 `.settings-mobile-nav` 同样可按 `group` 使用 Mantine Select 分组数据结构 `{ group, items }`，同时保留单一平面 `value`/`onChange` 契约。

### 3.3 方案 B · Raycast 低饱和微透色块 `NavTile`（`SettingsIcons.tsx`）

- 改造 `NavTile({ color, size = 18, children, ...rest })`：
  - 将 `color` 注入 `--nav-tile-color: color`，容器 SVG 使用 CSS 变量着色：
    - 浅色模式：`--nav-tile-bg: color-mix(in srgb, var(--nav-tile-color) 13%, transparent)`、`--nav-tile-bd: color-mix(in srgb, var(--nav-tile-color) 24%, transparent)`、`--nav-tile-fg: color-mix(in srgb, var(--nav-tile-color) 78%, var(--on-surface) 22%)`
    - 深色模式：`--nav-tile-bg: color-mix(in srgb, var(--nav-tile-color) 18%, transparent)`、`--nav-tile-bd: color-mix(in srgb, var(--nav-tile-color) 30%, transparent)`、`--nav-tile-fg: color-mix(in srgb, var(--nav-tile-color) 72%, white 28%)`
    - 选中态适当提升底色不透明度（Light 18% / Dark 25%）与边框（36%），保持温和且具有明确状态反馈。
  - 将全部 21 个 `NavTile` 内部图形元素中的硬编码 `fill="#fff"` / `stroke="#fff"` / `stroke="#D46A81"`（如 `DesktopPetIcon`、`SponsorsIcon`、`AboutIcon`、`SshHostsIcon`、`CommandSuggestionsIcon`）统一迁移为 `currentColor` 或透明线框修饰，确保微透淡底上符号清晰、无发白消失问题。
  - 保留 `SETTINGS_STRUCTURE_GLYPHS` 与 `SettingsGlyph` 原样不动，仅将侧栏从“彩虹砖墙”升级为 Raycast 微透图标；`settingsIconStyle === "classic"` 时继续渲染 17px 单色 Lucide 图标；`shared/ui/homeIcons.tsx` 完全不动。

## 4. 通用原语与 A 档 6 页逐页设计

### 4.1 统一 `SettingsSection` 与可排序列表行（`SettingsPrimitives.tsx`）

- `SettingsSection`：默认采用统一的**外部紧凑小标题（`12px` / `font-weight: 600` / `--settings-muted` 或清晰的微大写节标题感）+ 内部圆角分组卡片（`border-radius: 10px`、`--settings-group-bg`、1px 低噪边框）**；对于支持折叠的大区块（`.settings-section--card`），收紧折叠头部 padding 与 hover 态，去掉整页两种风格混用造成的割裂感。
- 新增轻量可选原语/样式类 `SettingsSortableList`（或 `.settings-sortable-list` + `.settings-sortable-row`）：用组内分割线列表行替代每条外面包一层 `Card radius="lg"`，将拖拽把手、标题/描述、示例文本/标签、上移/下移小按钮（默认淡显、hover/focus 清晰）与开关对齐到统一 44–52px 舒适行高。

### 4.2 A 档 6 页改造细节

1. **`GeneralSettingsPage.tsx` + `DataStorageSection.tsx` + `PerformanceSettingsSection.tsx`（通用）**
   - **浅/深色主题调色板网格**：重构 `PaletteCard` 为 **微缩 UI 预览卡**（`.settings-palette-card`）：
     - 顶部为一个迷你双栏界面缩略图（高约 `46px`，用 `swatches[0]` 背景、`swatches[1]` 文字线框条、`swatches[2]` 主色高亮按钮/选中条直观渲染出真实主题氛围），不再只是 3 个小方块。
     - 下方精简显示主题名称（加粗）与 1–2 行克制说明，右上角为干净的主色圆形对勾徽章，选中态仅用精致描边 + 极轻中性微亮，彻底告别“整卡变浅蓝”。
   - **字体大小与字体颜色**：
     - 字号改为标准 `SettingsRow`（左侧标题与说明，右侧紧凑滑块 `160px` + 数字框 `68px` 并排对齐）。
     - 字色改为标准 `SettingsRow`（右侧圆形色块触发按钮/原生拾色器胶囊 + 等宽 Hex 输入框 + 一键重置幽灵按钮，底部简洁对比度状态条）。
   - **数据存储与性能设置**：`DataStorageSection.tsx` 从裸 `<section className="ui-surface-card ...">` 迁入标准 `SettingsSection`（含目录信息面板 `--settings-subsurface` 与状态 Badge），`PerformanceSettingsSection` 与之节奏完全统一。

2. **`SidebarSettingsPage.tsx`（侧边栏）**
   - 移除 `精简模式` 外层的 `<Card className="border border-primary bg-surface-container-low">`，放回 `behavior` 分组第一行标准 `SettingsRow`。
   - `侧栏密度（舒适 / 紧凑）` 改用 `.settings-choice-grid` 2 列并排选择卡（配简洁密度示意小图或单行标题+说明，彻底消除双层全宽框）。
   - `侧边面板皮肤` 改用 `.settings-choice-grid` 2 列微缩卡片（左侧文字 + 右侧迷你双色侧板预览条）。
   - `实时统计卡片` 与 `系统资源监控卡片` 改用轻量 `.settings-sortable-list` 行（去掉嵌套 `<Card>` 边框），底部操作按钮收紧为精细次级按钮。
   - `终端工具栏` 10 个开关改用 `.settings-toggle-grid`（2 列网格，无嵌套 `Card` 堆叠，单行清晰紧凑）。

3. **`TerminalStatusBarSettingsPage.tsx`（终端信息栏）**
   - 保持现有开关与排序逻辑不变，将 `SortableStatusBarItemRow` 从嵌套 `<Card>` 改为复用 `.settings-sortable-list` + `.settings-sortable-row` 轻量列表行，统一拖拽把手、示例值等宽字体与分类 Pill 样式。

4. **`ShortcutSettingsPage.tsx`（快捷键）**
   - 将上方 4 个单独只有 1 个控件的 `SettingsSection`（换行快捷键、OSC52 查询、OSC52 写入、Tab 切换修饰键）合并为 2 个或 1 个结构清晰的 `SettingsSection`（使用 `SettingsRow` + 分段控件 `SegmentedControl` 或紧凑按钮组，减少 3 倍的纵向空白和卡片割裂）。
   - 将下方「快捷键绑定」从外层 `ui-surface-card` + 内嵌 14 张灰底 `Card` 改为 `SettingsSection` + 分组内扁平分隔行（`.settings-shortcut-row`），键帽 `<Kbd>` 增加微立体键帽边与等宽字距，录制中状态用克制主色光环/脉冲徽章标出，冲突提示保留语义 warning 色。

5. **`DeveloperSettingsPage.tsx`（开发者）**
   - 保持所有开关与重启确认逻辑不变；为每行前置图标增加统一的 `28px × 28px` 柔和微底容器（`.settings-row-icon-badge`），优化 Linux 图形模式选择器与 `<pre>` 诊断信息框为 `--settings-subsurface` + 等宽字体复制栏。

6. **`AboutSection.tsx`（关于）**
   - 将裸 `rounded-2xl` Tailwind 容器重构为与设置页一致的 10–12px 圆角卡片体系：
     - 顶部产品头部卡片（应用标识 + 名称 + 当前版本 Pill + 一句话定位 + 轻量能力标签）
     - 「应用更新」卡片（复用统一按钮与进度条样式；将 `bg-accent text-white` 修正为 `background: var(--primary); color: var(--on-primary)`，保障全主题对比度）
     - 「项目资源」2 列外链卡（Git 仓库 / 操作手册）与「作者信息」卡片统一视觉细节。

## 5. 场景矩阵验证（对照 `fix-triage-guide.md §5`）

| 场景维度 | 覆盖状态 | 预期表现与保护机制 |
|---|---|---|
| 明暗主题 & 24 色盘 | Light 12 套（含 `apple-pure` / `apple-mono` / `warm-paper` / `code-daylight`）+ Dark 12 套（含 `night-indigo` / `terminal-green` / `code-midnight` / `rose-moon`） | 所有颜色衍生自 `--surface*` / `--bg-*` / `--on-surface` / `--primary`，无硬编码白底或黑底；`bg-accent text-white` 修正为 `--on-primary` |
| 窗口尺寸与容器宽度 | `1200×800` / `900×600` / `350×600` | 宽屏下 `standard` 限 `780px`、`wide` 限 `1040px` 并居中；`<760px` 隐藏左侧栏切紧凑下拉；`@container settings-page` 保证 2 列网格按内容宽度自适配 |
| 用户字体字号 | `uiFontSize` = `13px` / `18px`，自定义 `uiFontFamily` 与 `uiTextColor` | Mantine `fontSizes.sm` 与 `--settings-font` 对齐，所有控件高度随 `--settings-font` 等比例伸缩，无文字截断或溢出行 |
| 国际化 | `zh-CN` / `en-US` | 所有新增分组标题、搜索提示与空态写入双方字典；较长英文标签使用 `overflow-wrap: anywhere` 与弹性列宽不撑爆卡片 |
| 焦点、键盘与浮层 Portal | Tab 遍历、Esc 穿透、Nested Modal/Select/Radix ConfirmDialog | 保持 `settings-scope` 挂载在 Portal 根与 `DialogPresentationProvider`；不修改 `useFocusTrap` 与 `hasOverlayAboveSettings`；可点击元素均保留 `focus-visible` 轮廓 |
| MCP 未保存离开拦截 | 在 `extensions` 编辑未保存时切换搜索结果中的其他 Tab 或点移动端 Select | `SettingsNav` 与 `SettingsLayout` 均只调用 `onTabChange`（`handleTabChange`），拦截逻辑完好无损 |
| 工作区背景图启用 | `data-workspace-background="true"` | 设置遮罩与内容画布保持不透明（`settings-visual-contracts.md §12`） |

## 6. 契约同步、架构合规与风险控制

- **文件行数约束**：严格遵守 `<2000` 行上限（当前 `settings.css` 1198 行，新增/替换控制在约 1300–1500 行内；所有编辑页面保持 200–900 行区间）。
- **契约更新**：在实施阶段同步更新 `.trellis/spec/frontend/settings-visual-contracts.md` 第 9 条（由“左对齐铺满、无 max-width”更新为“标准 780px / 宽页 1040px 居中阅读列宽与 Linear/Raycast 表面分组语言”）与第 14 条（说明 `refined` 侧栏 `NavTile` 采用方案 B 低饱和微透色块，首页与页内图标契约不变）。
- **回滚策略**：所有改动纯属前端展示层，无数据库迁移、无 store schema 变更、无 IPC 协议变动；若单个页面精修出现异常，可按提交颗粒度独立回退对应页面文件。
