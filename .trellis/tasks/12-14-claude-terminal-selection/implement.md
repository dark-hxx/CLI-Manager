# 实施与验证顺序

本轮用户指定先处理 R2，R1 暂缓。复现实验已经确认：备用屏中本地选区位置不变时，xterm 的 `getSelection()` 仍从当前缓冲区读取文字，原位置被覆写后返回了分隔线。修复边界为 `browser` 内的终端实例级选区读取与 `useXTermController` 复制入口，并在 `scripts/fixtures/terminalSnapshotMouse.ts`、`scripts/terminalSnapshotMouse.browser.mjs` 验证。普通 TUI 拖动没有 xterm 选区，不拦截或猜测 Claude 的剪贴板数据；该路径尚待现场验证。

1. 审批后再开始实现。当前仓库缺少 `.trellis/scripts/task.py` 与 `.trellis/workflow.md`，沿用现有任务文件格式手动维护状态，不恢复旧工具链。
2. 对照 `design.md` 的每个触点，先复现后修改。先跑经典模式无修饰键拖选，再独立跑全屏模式普通拖选复制与强制本地选区对照。使用真实 xterm 及合成 Claude 风格回复验证手势、选区可见性与实际文本；对比切换前后及拖选后重绘。单独追踪复制入口和写入顺序，区分无选区、坐标错位及写入被覆盖。合成数据测试不代替真实 Claude 全屏复制验收。
3. 对待改符号执行 GitNexus 上下游影响分析，报告调用者、流程与风险。初查 `createTerminalMouseInteractionOptions` 为 UNKNOWN，已文本确认 `XTermTerminal → useXTermController` 装配路径；无法视作低风险。CodeGraph 无可用索引，GitNexus FTS 降级。未复现部分保持待证，不凭猜测改手势或默认值。
4. 按现象分别形成根因陈述和已排除/受影响触点清单。先增加能捕获已确认错误的定向回归用例，再做最小边界修复；若需改变产品交互则先确认。风险点为共享终端控制器、Ctrl+C、TUI 鼠标透传、剪贴板授权和跨会话数据隔离。
5. 运行 `node --test scripts/terminalMouseInteraction.test.mjs scripts/terminalSnapshotMouse.test.mjs`（规划基线 22/22）和新增用例。用已安装的 Playwright 配置 `PLAYWRIGHT_MODULE` 运行 `node scripts/terminalSnapshotMouse.browser.mjs`。单独记录 Windows 桌面 Claude Code 实测与无法验证的条件。
6. 若有代码改动，更新 `CHANGELOG.md` 的 TEMP 与 `docs/功能清单.md` 对应终端条目，运行 `npx tsc --noEmit`、`npm run check:architecture -- --strict` 和 `node .gitnexus/run.cjs detect-changes --scope all --repo .`。不提交或同步 Git。
