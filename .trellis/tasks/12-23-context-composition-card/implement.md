# 实施计划

1. Rust：`features/history/context_composition.rs` + 命令注册 + `tests/context_composition.rs`。
2. 前端：请求与归一化 `features/history/api/contextComposition.ts`、作用域 Hook、`ContextCompositionCard`。
3. 设置：卡片键、默认值、顺序迁移、设置页选项。
4. 中英文文案、契约文档、CHANGELOG 与功能清单。
5. 校验：`tsc --noEmit`、`cargo check`、相关 Rust 测试、架构检查、真实日志对照。

6. P2：公共计算留在 `context_composition.rs`，各来源解析拆到 `context_composition/<source>.rs`；没有分支结构的来源共用 `linear.rs`。来源规则与已知限制见契约文档。

影响分析：GitNexus 索引未收录 `TerminalStatsPanel`、`migrateTerminalStatsCardOrder` 等前端符号，返回 UNKNOWN；已用文本搜索确认触点为 `TerminalSidePanel`、`TerminalTabsView`、`SidebarSettingsPage`、`settingsStore` 加载与 `syncSettings`。
