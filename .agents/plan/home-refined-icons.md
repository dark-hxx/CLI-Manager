---
skill_plan_version: 1
status: completed
plan_id: home-refined-icons
agent_id: codex
workdir: F:/work/code/rust/CLI-Manager
created_at: 2026-11-04
scope: 桌面首页功能图标随精致图标开关切换，保留模型品牌图标
acceptance:
  - 首页功能图标实时切换，经典样式可恢复
  - 模型与品牌、自定义项目图标保持不变
  - 主题、布局、可访问性及持久化兼容
validation:
  - npx tsc --noEmit
  - npm run check:architecture -- --strict
  - npx vite build
  - 图标切换及品牌隔离定向测试
  - 人工检查浅深主题、中英文、折叠侧栏及分屏
---

# 首页精致图标实施计划

## 现状与方案
settingsIconStyle 已持久化并纳入偏好同步。设置图标位于 settings/components/SettingsIcons.tsx；首页 SidebarHeader、SidebarFooter 与 useTerminalToolbarRenderer 使用 shared/ui/icons。

推荐在 shared/ui 提供窄范围的功能图标组件与 SVG 图形，读取现有偏好并保留经典图标分支。复用设置图标中适用的纯图形时将其下沉共享层，禁止首页引用设置私有组件。避免直接替换 shared/ui/icons 的全部导出，以免波及品牌和其他页面；不采用重复维护各功能域图标集的方案。

## 实施步骤
1. 盘点 SidebarView/Header/Footer、项目节点、终端标签、useTerminalToolbarRenderer 与空状态的实际图标；记录功能图标和保留项，逐符号 impact。
2. 在 shared/ui 建立有明确名称的精致图标组件，保持 size/className/strokeWidth/aria 等调用契约；统一网格、留白、线宽，导航入口可使用柔和底板，操作图标保留状态色。
3. 按侧栏、项目节点、终端工具栏及空状态分批接入，每批检查切换行为；拖拽浮层复用相同图标渲染。
4. 更新设置开关中英文说明及必要的架构契约，复用原 settingsIconStyle 字段，避免持久化迁移。
5. 验证两种风格和品牌隔离，执行类型、构建与架构检查；更新 CHANGELOG.md 和 docs/功能清单.md 的 TEMP 记录。

## 伪代码
```tsx
function HomeFunctionIcon({ name, classic: Classic, ...props }) {
  const refined = useSettingsStore(s => s.settingsIconStyle === 'refined');
  const Icon = refined ? HOME_FUNCTION_GLYPHS[name] : Classic;
  return <Icon {...props} />;
}
// 品牌与模型组件不通过 HomeFunctionIcon。
```

## 关键文件
- src/shared/ui/：新增精致功能图标窄入口。
- src/features/settings/components/SettingsIcons.tsx：按实际复用需求下沉纯图形。
- src/features/projects/components/SidebarHeader.tsx、SidebarFooter.tsx、SidebarView.tsx：首页侧栏入口。
- src/features/terminal/hooks/useTerminalToolbarRenderer.tsx、components/TerminalToolbarControls.tsx：终端工具栏与拖拽。
- 项目节点、终端标签、空状态组件：执行前按符号继续定位，避免遗漏。
- src/features/settings/components/pages/GeneralSettingsPage.tsx、src/shared/i18n/messages/settings.*.ts：说明覆盖范围。

## 场景与风险
按任务 PRD 覆盖主题、语言、折叠/左右停靠、分屏/全屏、WSL/SSH/Worktree、Hook 状态与空状态。避免彩色底板遮蔽危险/选中状态；保留操作按钮原尺寸与可访问名称。共享图标不导入功能域；不增加新依赖。

## 验证
定向测试覆盖开关两种分支、品牌隔离和代表性首页入口；执行 npx tsc --noEmit、npx vite build、npm run check:architecture -- --strict。按项目规定不启动服务或桌面应用，实际视觉由人工检查，未检查项明确记录。

## 交付验证

23 项定向测试、TypeScript 检查、Vite 生产构建和严格架构检查通过。构建仍提示混合静态/动态导入与大分包。桌面实际视觉、中英文手动切换尚待人工验收；未自动提交本次代码。
