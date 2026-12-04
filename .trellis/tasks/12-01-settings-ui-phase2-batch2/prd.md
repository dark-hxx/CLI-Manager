# PRD — 设置页 Linear / Raycast 视觉优化（第 2 期批次 2）

## 1. 背景与范围

继首期（第 0 层底座 + 6 个纯界面页）、主题一致主按钮修复与第 2 期批次 1（5 个高频页，本地提交 `cdca5b40`）之后，本批次完成剩余 6 个重业务设置页的纯前端视觉与布局对齐（零业务逻辑、IPC、Store 或 Schema 改动）：

1. **模型价格**（`ModelPricingSettingsPage.tsx`）
2. **桌面宠物**（`DesktopPetSettingsPage.tsx`）
3. **状态栏**（`StatuslineSettingsPage.tsx`、`StatuslineProfileBar.tsx`、`CodexStatuslineEditor.tsx`、`AgyStatuslineEditor.tsx`）
4. **SSH 主机**（`SshHostsSettingsPage.tsx`）
5. **MCP 与 Skills**（`ExtensionCompactRow.tsx`、`GlobalMcpPanel.tsx`、`GlobalSkillsPanel.tsx`、`SkillInventoryPanel.tsx`）
6. **供应商**（`NativeProviderTypeTabs.tsx`、`NativeProviderCommonConfigSection.tsx`、`NativeProviderCatalog.tsx`、`NativeProviderCard.tsx`）

## 2. 核心问题

- **模型价格**：主动作按钮旁 3 个高饱和淡色按钮偏重，缺失模型行及弹窗数字输入框缺少轻量列表与 2×2 表单排布。
- **桌面宠物**：4 个外层区块使用粗边框旧卡片与过重区头，`ToggleRow` 未统一到 `SettingsRow`，网格仍受 `SimpleGrid type="container"` 768px 阈值限制且 `<Alert>` 风格割裂。
- **状态栏**：Claude / Codex / Agy 编辑器及顶部切换器仍用旧 `Card` 与全宽 `SegmentedControl`，Codex 可用项在窄/中容器下容易塌陷。
- **SSH 主机**：顶栏按钮依赖未定义的 `.ui-button-primary` / `.ui-button-secondary` 类名，树容器和行分割线仍使用高对比粗边框与 `font-bold`。
- **MCP 与 Skills / 供应商**：行卡片、警告横幅、库存清单、空状态盒及公共配置折叠卡尚未对齐 Linear / Raycast 表面层级与低噪边框令牌。

## 3. 验收与边界

- 保持全宽自适应流式布局、`settings.css` 与全部文件 `< 2000` 物理行、15 组定向测试（87 项用例）与生产构建全绿。
- 严格保留 `extensionsSettingsLayout.test.mjs`、`nativeProviderCatalogSelection.test.mjs`、`settingsDialog.test.mjs` 等所有静态与运行时契约。
