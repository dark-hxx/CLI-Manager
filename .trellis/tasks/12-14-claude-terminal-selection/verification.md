# 2026-12-14 · R2 本地选区路径

## 结论与边界

备用屏本地拖选结束后，xterm 仍按原坐标读取复制时的缓冲区。测试先选择两行中文，再将同一位置重绘成两行分隔线，修复前快捷键所用读值和 DOM 复制事件均返回分隔线；这一步没有经过系统剪贴板。另外，在 SGR 的 1000、1002、1003 模式下，右键按下发送鼠标报告会在 contextmenu 前清空选区。

这是确定复现的两处本地问题，不是对反馈者现场的唯一归因。普通拖选交给 Claude 时没有 xterm 选区，不能从本地选区恢复其复制值。需现场区分松手自动复制和手动复制；未验证实际 Claude 进程、系统剪贴板落地或由 Claude 发出的 OSC 52。R1 暂缓。

## 触点

- 已改 `TerminalSelectionCopy.ts`、`useXTermController.ts`：每个桌面终端在备用屏本地拖选完成时保存一份文字及坐标，限同一有效选区，快捷键、右键、菜单和原生复制读取。重新选择、清除、切屏、调整尺寸及卸载失效。有效本地选区右键不再先上报。
- 已查 `XTermTerminal`、`XTermView`、`PaneLeafView`：装配和显示容器，无需改动。`TerminalMouseInteraction` 维持平台修饰键和上报策略；`useTerminalInput` 的删除、替换和输入选区不读复制快照。OpenCode 专属键盘捕获不在 Claude 路径。
- 已查 `useTerminalOsc`、`systemClipboard`、`terminalSnapshot`：不参与本次本地读取错误的产生，未改协议、授权或写入行为。未改普通屏、Web/Tap、PTY 或 CLI 设置。未添加日志或持久化选区。
- GitNexus 文件级上游 `useXTermController.ts` 为 LOW，2 个直接导入、共 6 个文件、0 个已识别流程。符号查询 UNKNOWN；索引属于另一分支，`detect-changes` 的 all、unstaged 均未识别实际差异，不作为无影响证明。已用源码引用和 Git 差异复核。

## 验证

- `node scripts/terminalSnapshotMouse.browser.mjs`：Edge + 真实 xterm，117 个场景通过，含重绘后读取、原生复制事件、右键有无选区、重选同坐标真实横线、普通拖动、切屏及普通屏对照。
- `node --test scripts/terminalMouseInteraction.test.mjs scripts/terminalSnapshotMouse.test.mjs scripts/openCodeTuiClipboard.test.mjs scripts/terminalOsc52.test.mjs`：50/51。基线 `scripts/terminalOsc52.test.mjs:137` 要求 `rawText`，而 HEAD `useTerminalDisplay.ts:524` 已用 `snapshotText`，两文件均未改动。
- `npx tsc --noEmit`、`npm run check:architecture -- --strict`、`git diff --check` 通过。
