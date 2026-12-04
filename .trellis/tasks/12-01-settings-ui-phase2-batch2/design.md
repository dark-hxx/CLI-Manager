# Design — 设置页第 2 期批次 2（6 个复杂页面）

## 1. GitNexus 上游影响确认

全部 6 个入口页面（`ModelPricingSettingsPage`、`DesktopPetSettingsPage`、`StatuslineSettingsPage`、`SshHostsSettingsPage`、`NativeProviderSettingsPage`、`GlobalExtensionsPage`）均已运行 `node .gitnexus/run.cjs impact <symbol> --direction upstream --repo .`，结果均为 **`risk: "LOW"`**（`impactedCount: 1`，仅 `SettingsModal` 调用）。

## 2. 新增共享 CSS 类（`src/styles/components/settings.css`）

- `.settings-pet-grid` / `.settings-pet-card`：自适应宠物网格卡片与柔和选中框线
- `.settings-ssh-toolbar` / `.settings-ssh-btn`（`--primary` / `--secondary`） / `.settings-ssh-tree` / `.settings-ssh-group-header` / `.settings-ssh-row`：补全 SSH 页真实主题按钮与轻量树表表面样式
- `.settings-ext-row`：MCP 与 Skills 扩展列表行的表面与选中态令牌

## 3. 各页改造策略与契约保护

- **模型价格**：统一表格 header/divider/hover 与中性次要按钮 tokens；外层迁入 `.settings-template-panel`；缺失模型迁入 `.settings-flat-list`；候选审查迁入 `.settings-subpanel`；价格表单 4 个 `NumberInput` 排成 `.settings-form-grid` 2×2。
- **桌面宠物**：`ToggleRow` 委派给 `SettingsRow`；4 个外层区块迁入 `SettingsSection`；`Alert` 改为 `.settings-callout`；宠物卡片网格改为 `.settings-pet-grid` + `.settings-pet-card`。
- **状态栏**：顶部切换器与 Claude/Codex/Agy 编辑器面板统一迁入 `.settings-template-panel` 与 `.settings-subpanel`；Codex 可用项采用 `.settings-form-grid`；Agy 列表采用 `.settings-flat-list`；`StatuslineProfileBar` 外部检测条采用 `.settings-callout[data-tone="warning"]`。
- **SSH 主机**：重构顶部栏、队列卡片、主机树容器与分组/主机行字体层级，修复未定义 `.ui-button-*` 类名，不动编辑器与集成弹框业务。
- **MCP 与 Skills**：不动 `GlobalExtensionsPage.tsx` 与 `NativeMcpPanel.tsx`（满足 `extensionsSettingsLayout.test.mjs`）；`ExtensionCompactRow` 使用 `.settings-ext-row`；`GlobalMcpPanel` 与 `GlobalSkillsPanel` 空状态使用 `.settings-empty-box`，提示改用 `.settings-callout`；`SkillInventoryPanel` 使用 `.settings-subpanel` + `.settings-flat-list`。
- **供应商**：不动 `NativeProviderSettingsPage.tsx`（满足 `nativeProviderCatalogSelection.test.mjs`）；精修 `NativeProviderTypeTabs`、`NativeProviderCommonConfigSection`、`NativeProviderCatalog` 空状态与 `NativeProviderCard` 图标底板。
