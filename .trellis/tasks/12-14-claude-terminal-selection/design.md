# 诊断边界与验证设计

## 已知链路与待证假设

尚未确认现场根因。先区分鼠标手势的接收方，再区分选区建立、内容读取和系统写入。只有在对照实验确定首次偏离预期的边界后，才在该层修复。

### 按反馈模式分别验证

- R1：将用户所称 CLI 对应到经典渲染，使用 `/tui` 查询可用版本的实际模式。先复现不按修饰键的拖选。`node_modules/@xterm/xterm/src/browser/services/MouseService.ts:381` 根据实际鼠标协议切换本地选区；模式名称本身不能证明上报开关。对比正常与异常实例的鼠标事件目标、协议开关、选区是否建立或在输出时被清除。特别验证从开启跟踪到关闭及切回后的状态，不假定存在残留。
- R2：按 [Claude Code 全屏文档](https://code.claude.com/docs/en/fullscreen) 区分 Claude 处理普通拖选（含 Copy on select 开关）与 xterm 强制本地选择（Windows/Linux Shift，macOS Option）。分开测试松手即复制、显式复制。对照相同回复在滚动、输入区重绘前后的鼠标坐标、发送给应用的坐标编码、首个复制值及最终粘贴值。仅当实际观察到 OSC 52 时，才沿 `src/features/terminal/hooks/useTerminalOsc.ts:71` 验证其载荷与写入，不能用 xterm 本地选区解释所有复制。

| 触点 | 证据与检查 |
| --- | --- |
| `src/features/terminal/components/XTermTerminal.tsx:6` → `src/features/terminal/hooks/useXTermController.ts:923` → `src/features/terminal/browser/TerminalMouseInteraction.ts:14` | 生产策略允许 TUI 收普通鼠标事件。记录实际 tracking 模式，并对比普通拖选与平台强制拖选；仅普通拖选失败不足以证明异常。 |
| `node_modules/@xterm/xterm/src/browser/services/SelectionService.ts:437`、`:203` | 强制选区由本机平台修饰键决定；读取时按坐标访问当前缓冲区。用合成数据对比鼠标松开与复制时的坐标、活动屏、滚动位置和对应字符，验证是否发生重绘错位。只读依赖。 |
| `src/features/terminal/hooks/useTerminalInput.ts:539`、`:754` | 检查输入区程序化选区与鼠标拖选间的状态切换，未证实横线来自输入框。 |
| `src/features/terminal/hooks/useXTermController.ts:1239`、`:1279`、`:1430`、`:1465`、`:1764` | 区分右键、配置快捷键、Ctrl/Cmd+C 与菜单；核对取值时机、选区清理和焦点归属。无选区的 Ctrl+C 不能用作试探。 |
| `src/features/terminal/hooks/useXTermController.ts:473`、`src/shared/platform/systemClipboard.ts:18` | OSC 52 可独立排队写入；用测试替身对比是否存在第二次写入，并排除无选区时沿用旧剪贴板。不得据此推断 Claude 已发出 OSC 52。 |
| `src/shared/lib/terminalSnapshot.ts:21` | 对照同一实例切回和快照恢复，不能用关闭跟踪或清空会话来掩盖异常。 |

## 场景与边界

- 主要对照：普通屏/备用屏、上报开/关/动态切换、滚动历史/底部、静止/重绘、短行/中文换行、分隔线、鼠标与键盘输入选区交替。
- 状态对照：单会话/跨会话与 Workspan、当前与其他分屏（含嵌套）、窗口失焦/最小化/托盘返回、侧栏与专注模式改变尺寸。检查焦点、几何及选区是否属于同一终端。
- 本地 Shell、WSL/Bash、SSH、Worktree 与 Hook 安装状态不决定本机选择修饰键。以相同终端字节流作控制，若出现来源差异再追上游。不得按进程名绕过通用策略。
- 不假定两个故障同源，不缓存任意上一次选区，不过滤横线，不记录用户对话及剪贴板正文。无数据迁移，回滚限于后续已证实的改动。
