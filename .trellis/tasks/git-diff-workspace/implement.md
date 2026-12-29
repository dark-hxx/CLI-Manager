# Git 差异工作区实现计划

## 计划状态

- [x] 阶段 0：实现前技术调研（主调用链、合成 numstat、现存工作区差异归属检查完成；tab/newline 特殊文件名的实机实验受 Windows 文件系统限制，遇不确定记录保守降级）
- [~] 阶段 1：Reader 统计模型与 numstat 解析（实现完成；本轮定向 numstat crate 测试 4 项通过；完整测试仍被并行 terminal_view/markdown/tests.rs 的旧调用签名问题阻塞）
- [~] 阶段 2：Git 变更列表状态颜色和增删行数（整 crate check 与相关 Git 测试通过，实窗布局待验）
- [~] 阶段 3：中央独立 diff 标签状态、混合标签栏、关闭与恢复已接入；整 crate check 通过，实窗与生命周期单测待验
- [~] 阶段 4：diff 打开、取消/迟到结果校验、刷新、只读渲染、源文件跳转与快捷键拦截已接入；check 与 Git 模块测试通过，实窗待验
- [ ] 阶段 5：边界回归、文档和交付验收

## 阶段 0：实现前技术调研

### 需要确认

- [x] 补读 `.trellis/spec/guides/task-delivery-checklist.md`、`fix-triage-guide.md`、frontend/backend spec 与 terminal contracts。
- [x] 检查 `Files.reset`、`leave_pane`、`reclaim_documents`、`resume_file_pane` 的状态生命周期；隐藏 pane 与关闭 tab 分离，普通 Draft LRU 不适合直接托管 diff payload。
- [x] 检查 `src/input.rs` 的文件编辑器快捷键、Ctrl+Tab、Ctrl+W 和 AI path 路由；活动 DiffTab 必须只读消费输入，不能 fallback 到 `preview_key` 或终端。
- [x] 检查 `src/ui.rs::desk`、`terminal_tabs.rs::tabs_bar/file_session_tab` 对 `has_file_tabs` 和 pane visibility 的依赖；仅 diff 时也须扩展中央 pane 和编辑器 session tab 可见性。
- [x] 检查 `accept_status`、项目切换和 watcher refresh；status cancel 与用户 diff 请求须独立，刷新不能隐式关闭已开的 diff。
- [x] 用合成临时 Git 仓库验证 `git diff --numstat -z` 与 `git diff --cached --numstat -z` 的普通、中文、空格、binary、同路径双组记录；Windows 文件系统拒绝创建含换行名称，故 newline-path 实验失败且不应视为已验证；tab/newline、mode-only、submodule、冲突格式仍待补验证或实现时保守降级。
- [x] 确认 numstat scan 不依赖 `wsl::modified`；WSL 走现有 Git runner，读取失败/截断降级为 unavailable，不改远端协议。
- [x] 基线检查：目标 Git 文件起始无未提交差异；同期工作区现存 `.gitignore`、`.trellis/index.md`、`CHANGELOG.md`、功能清单、额外 docs、`src/files/markdown_blocks.rs`、`src/terminal_view.rs`、`src/terminal_view/answers.rs`、`src/terminal_view/markdown.rs`、`.alma/` 等变更，均不重置、不夹带。
- [~] 当前 `cargo check --workspace` 通过；reader numstat crate 测试 4 项通过。完整 cargo test 仍被并行 `src/terminal_view/markdown/tests.rs` 渲染测试缺少新 `cx` 参数阻塞，未改该文件。
- [x] 对改动符号执行 GitNexus impact；低风险调用者已复核。最终 detect_changes 覆盖了并行 Markdown/answers 工作区差异，整体 risk=HIGH，不代表本任务单独风险。

### 调研决策门

开始编码前确认：

- [x] 普通 numstat 记录与 staged/working 分组差异已用合成仓库验证；特殊路径和特殊对象需继续确认或明确降级。
- [x] DiffTab 所有者、内存预算/淘汰（每项目当前实现总数上限 16）、项目切换留存、关闭回退及活动焦点策略已明确并实现。
- [x] 已定位普通 Draft 保存/AI context/键盘路由边界；编码时必须显式拦截活动 diff，避免 fallback 到 preview/终端。
- [x] 变更边界限定于 Git reader/list、文件 pane/diff tab、快捷键与关闭路由以及本任务文档；既有其他 dirty/unknown 路径未重置、未覆盖。

## 阶段 1：Reader 统计模型与解析

**目标文件**：`src/git/reader.rs`。

- [x] 增加逐 Change 统计状态，显式表示 counts、binary、not applicable、unavailable；不以 0 表示未知。
- [x] status 成功后分别读取 staged 与 working numstat，延用 Git 环境隔离、超时、输出限额、取消及 WSL 适配。
- [x] 使用 `-z` 记录解析并按 `(Group, PathBuf)` 关联；缺失、截断和错误不能误配。
- [x] Untracked、conflict、binary、rename（当前禁用）与子模块按研究结论降级或不适用。
- [x] status 仍可用而 numstat 失败时保留列表、将行统计标为 unavailable。
- [~] 增加 parser、binary、截断、特殊 tab/newline 字节、同路径 staged/working、子项目 pathspec、失败降级、缺失/重复/截断记录和展示过滤测试。独立 harness 4 项纯逻辑 + 3 项 reader 测试通过；整 crate 测试仍被并行回答预览模块编译错误阻塞。
- [ ] 比较 Patch 当前行计数与 numstat 的定义；若差异（如无 newline、二进制或 mode-only change），明确分别使用场景并加测试，不强求不等价口径相同。

## 阶段 2：Git 变更列表 UI

**目标文件**：`src/git/changes.rs`。

- [x] 按状态映射 Theme 语义色并保留状态 badge。
- [x] 对 Counts 展示 +added/-removed；未知和不适用不渲染为 0。
- [~] 文件行保留路径截断、统计与 index button；分组行新增状态图标、语义色及浅色底层级。窄栏实窗仍待验。
- [ ] 不改分类筛选、树/平铺、折叠、暂存动作与唯一文件数统计。
- [~] 增加了计数可见性纯逻辑测试；实窗及窄栏布局未验。

## 阶段 3：中央 DiffTab 状态与可见性

**目标文件**：`src/files.rs`、`src/files/pane.rs`，必要时 `src/files/diff.rs`。

- [~] 独立 DiffTab / key / payload / load state 已定义，key 包含 project + root + path + group；最多保留 16 个 diff 快照。
- [x] 添加 diff tab 集合与活动 tab；普通文件仍由 drafts/active_draft 管理。
- [~] 明确 `Files.reset`、`leave_pane`、项目切换、隐藏恢复、关闭回退；超出 16 项淘汰最久未访问项。
- [x] 让 `has_file_tabs`、`file_pane_visible`、`file_pane` 与既有 `ui.rs::desk` 依据扩展后的 tab/visibility 查询支持 diff-only 中央工作区。
- [x] 中央 tab bar 支持两类标签的标识、激活、关闭和中键关闭；diff close 不经过普通文档确认；关闭活动项后按最近访问的有效标签回退。
- [x] 对活动状态、dirty、saving、编辑目标建立显式分支，diff 不进入普通文档模型。

## 阶段 4：打开、加载、刷新和只读渲染

**目标文件**：`src/git.rs`、`src/files/pane.rs`，必要时新增 `src/files/diff.rs`；调用路由按阶段 0 调研决定是否最小修改 `src/files/editor.rs` / `src/input.rs`。

- [x] Git staged/working 文件行点击打开或激活对应 DiffTab；untracked 仍调用 `open_document`。
- [x] `open_file_diff` 不再把用户带回 Git 详情面板；Git 行点击与现有入口共用中央 DiffTab。旧 `git_detail` 仍保留为未接入的旧路径待清理。
- [x] 把现有 Patch 只读渲染迁到中央 diff 视图；显示 path/group/count/clipped/binary/loading/error 状态。
- [x] 后台结果按 project/root/path/group/request/cancel 身份验证；关闭、重开、切项目时拒绝迟到结果。
- [x] 增加手动刷新；Git status refresh 不隐式关闭 diff 标签或重置 diff scroll。
- [x] “打开工作区文件”走 `open_document`，保留现有草稿，不写入 patch。
- [x] 活动 diff 无编辑、保存、撤销、dirty 状态；消费文本输入并拦截保存/撤销/剪切/粘贴/全选，Ctrl+W 和 Ctrl+Tab 保持工作区行为。
- [x] AI 路径入口在活动 diff 下不执行、不复制 patch；AI 上下文按钮仅存在普通文件 header。
- [ ] 补齐完整 GPUI 状态模型测试：相同 key 复用、不同 group 分开、关闭回退、迟到结果拒收、项目隔离（Git 模块现有 29 项通过，不含 diff Workspace 生命周期单测）。

## 阶段 5：回归、文档与交付

- [~] 前轮 `cargo fmt --all -- --check` 通过；提交前重跑被并行 `src/find.rs:68` 格式差异阻塞，未修改该文件。本任务 9 个 Rust 文件定向 `rustfmt --check --edition 2024 --config skip_children=true` 通过。
- [x] `cargo check --workspace` 通过；`git diff --check` 通过。
- [~] `cargo test --bin cli-manager git:: -- --nocapture` 通过 29 项。reader numstat 4 项与真实同路径 staged/working 集成测试 1 项也通过。整个 `cargo test` 仍被并行 `src/terminal_view/markdown/tests.rs` 两处调用缺少 `cx` 参数阻塞，未改并行 Markdown 文件。
- [~] 全项目 Clippy `-D warnings` 当前报 10 项非本任务文件既有 lint；本任务唯一 `collapsible_if` 已修正。将这些既有 lint 明确逐项允许后 Clippy 无诊断，但这不等于严格全项目 Clippy 通过。
- [ ] 实窗中文与英文、浅/深主题、常规/窄窗验收；CapGo 不在当前 PATH，无法按项目实窗捕获方式检查窗口。
- [ ] 实窗检查 staged、working、同路径双状态、untracked、binary、conflict、加载失败及刷新。
- [ ] 实窗检查 Git → diff 标签 → 普通源文件编辑/保存 → 返回 diff；确认未保存草稿不丢、diff 不可写。
- [x] 已更新 `CHANGELOG.md`、`docs/功能清单.md` 与本任务状态；实窗验收尚未执行，文档已明确注明。
- [x] 提交前 `git diff --cached --check` 通过，已检查暂存范围和剩余差异；共享的 `src/files.rs`、`CHANGELOG.md` 与功能清单仅暂存本任务片段，回答预览及其他并行改动保留在工作区。
- [x] 用户已要求本地提交。已执行 GitNexus `detect_changes({scope:"all"})` 及 staged 检查：暂存范围为 56 个已索引变更符号、7 条受影响流程，risk=HIGH；已复核 Git 面板和文件会话调用链。索引不完整覆盖新增 diff 模块，不能把图谱结果视为完整安全保证。未授权推送。

## 每阶段退出条件

- Reader 阶段：所有数据来源和 unknown 语义可由测试验证，UI 不参与统计推导。
- 列表阶段：颜色和数字不改变现有 Git 操作行为，窄栏布局通过实窗检查。
- 状态阶段：DiffTab 与 Draft 明确分离；只打开 diff 时中央区能出现，项目切换状态可解释。
- 交互阶段：加载及切换竞态有测试；真实文件草稿与 diff 标签互不覆盖。
- 最终阶段：命令结果、实窗未测项、剩余风险都如实报告。
