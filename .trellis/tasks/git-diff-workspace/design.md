# Git 差异工作区：技术调研与设计

## 状态

实现前调研记录。该文档描述已核实现状和建议方案，不表示功能已实现。技术结论以当前工作树源码和 `master` 只读对照为依据。

## 参考来源

- GPUI：`src/git.rs`、`src/git/reader.rs`、`src/git/changes.rs`、`src/files.rs`、`src/files/pane.rs`、`src/files/editor.rs`、`src/ui.rs`。
- master：`src/features/git/api/GitDiffEditorHost.tsx`、`GitDiffEditorTabs.tsx`、`gitDiffWorkspaceStore.ts`、`src/features/git/components/GitTreeNode.tsx`、`src/features/git/components/workspace/GitChangedFilesTree.tsx`。
- GPUI 约束：`.trellis/spec/frontend/index.md`、`.trellis/spec/backend/index.md`、`.trellis/spec/index.md`。

## 当前调用链和状态所有权

### 当前 Git diff

- `Workspace::open_file_diff` (`src/git.rs`) 克隆当前 Change、切到 Desk/Git panel 后调用 `view_change`。
- `view_change` 创建 `GitPanel.detail`，后台调用 `reader::diff`，返回时仅检查 cancel token、项目 ID、项目根和当前 detail。
- `git_detail` 在 Git 面板内绘制 patch，提供返回列表、打开工作区文件和刷新。
- `src/git/changes.rs::git_row` 的文件点击调用 `view_change`；untracked 由 `view_change` 转去 `open_document`。

### 当前普通文件工作区

- `Files.drafts: BTreeMap<Key, Document>` 维护真实文件标签，`Key` 包含 project/root/path。
- `Document::Text(Draft)` 持有 Buffer；编辑键、保存、dirty/关闭确认和文件 AI reference 依赖普通 Draft。
- `Workspace::file_pane_visible` 以 `active_draft` 和 drafts 集合判断中央面板；`file_pane` 从 `file_keys` 构造标签并按 Document body 渲染。
- `ui.rs::desk` 依据 `has_file_tabs`、`file_pane_visible` 和 Workspan 布局决定是否显示中央区。
- `copy_document_reference` (`src/files/pane.rs`) 只从普通当前 Draft 获取 source Buffer，AI context 只生成路径/行号，不含正文。新增 diff 活动类型后须保证该入口不会把 diff 当文件 Draft。

### 当前 Git reader

- `scan_path` (`src/git/reader.rs`) 调用 `git status --porcelain=v2 -z --branch --no-ahead-behind --no-renames --untracked-files=all ...`。当前没有 numstat。
- `Change` 只有 `path`, `group`, `mark`。
- `parse_status` 将 staged、working、untracked 拆成组；同路径 staged + working 会有两个 Change。冲突记录为 `U`。
- `file_change` 逆序选择路径 Change，当前磁盘工作区入口优先 Working。
- `diff` 对 staged 加 `--cached`；working 不加。它拒绝 untracked，逐行解析 patch 计算 `Patch.added/removed`，二进制标 `binary`。冲突没有专门 diff 语义。
- 该模块已有 bounded output、12 秒超时、取消、`--no-ext-diff`/`--no-textconv`、外部过滤器检查和 WSL 路径适配。新统计路径须遵守相同防护。
- `CommitFile` 已有 `Option<u64>` added/removed，但来自提交详情数据；不得误认为可直接复用于工作区 Change。

## master 对照结论

- master 的 diff 是独立 diff tab/state，不伪装成普通文件编辑器；打开真实 source file 是单独操作。
- master 的 Git 文件行按状态上色，同时展示 status icon 和有效时的 `+added/-deleted`。
- master 的实现基于 Tauri、React、Zustand 和 Git transport。GPUI 只借鉴用户可见语义与数据边界，状态归属和渲染需按 GPUI 的 Workspace/Files/reader 架构设计。
- master 的功能更广（discard、partial staging、commit 等），这些不属于本轮范围。

## 推荐设计

### A. Reader 统计

1. 为每条 Change 增加明确的统计状态，不能将缺省映射为 0。语义至少为 `Counts { added, removed }`、`Binary`、`NotApplicable`（如 untracked/conflict）和 `Unavailable/Unknown`。具体 Rust enum 以实现时命名为准。
2. 在 status 扫描之后分别获取 staged 与 working numstat：staged 对应 index→HEAD，working 对应 working tree→index。按 `Group + PathBuf` 关联，不依赖状态顺序、展示树序号或空格拆分。
3. `--numstat -z` 的记录解析需核对 Git 对路径和 rename 的 NUL 格式；当前 `--no-renames` 保持不变。记录截断时只接受完整 NUL record，缺记录保持 unavailable。
4. binary 的 `-/-` 视为 Binary；untracked 不伪造 numstat，冲突不报告普通 staged/working 数字。
5. 统计获取失败与 status 获取失败分开处理：若 status 可用，统计失败降级为 unavailable，不把整个变更列表丢弃。
6. 考虑两条额外 Git 命令对大仓库扫描延迟的影响；沿用单命令超时、输出上限、取消 token、Git 环境隔离和 WSL 适配，记录必要的 timing/性能验证。

### B. Git 行呈现

- 在 `git_row` 文件分支处根据 Change.mark 选择主题语义色，保留现有状态 badge；master 的固定 web 色值不复用。
- 行尾仅对 Counts 展示 `+N` / `-N`，数量用绿色/红色；binary、conflict、unknown、untracked 不显示为 `+0 -0`。
- 首版不加全局增删总计。现有分类文件数保持唯一 path 的统计语义；行数按 Change 记录，staged 和 working 同路径可分别展示。
- 不更改现有 tree/flat、筛选、折叠和 index button 逻辑。

### C. 中央 diff tab

- 在 `Files` 或 Workspace 所属状态增加独立 `DiffTab` 集合及活动 tab 身份；不要将 DiffTab 放进 `drafts`。
- DiffTab key 推荐 `(project_id, canonical root, relative path, Group)`；group 必须参与 key，以分开 staged 和 working patch。
- tab 保存只读 Patch/error/loading、请求代次、打开顺序/访问顺序和独立 scroll state（必要时通过 UI state 与后台 payload 分开）。
- `file_pane_visible`、`has_file_tabs`、`desk` 的显示条件扩展为“存在普通文件或 diff tab，且活动标签属于当前项目/root”。普通文件 session tab 的 dirty/关闭逻辑不能误算 diff。
- `file_pane` 标签栏合并展示两种身份，关闭 diff 不调用 `request_close_documents`；关闭活动 tab 后按相邻或最近访问的有效标签回退。
- 主体按活动类型分支：普通 Document 保持现有渲染；DiffTab 显示只读 `Patch` 视图、状态/统计、刷新、打开工作区文件。
- 原 `git_detail` 可按增量迁移：先复用既有 patch row rendering，再删除/收窄旧 detail 路径，避免同时保留两个可见 diff 状态入口。
- Git list 点击 tracked Change → open/focus DiffTab；untracked 仍 `open_document`；标题栏“预览工作区文件”始终打开普通 Document。

### D. 生命周期、编辑和 AI 边界

- 后台请求捕获 project/root/path/group/tab id/generation。回 UI 后全部校验；关闭、项目切换、相同 tab 重载后旧结果不得写入。
- project reset 只保留与目标项目/root 匹配的 diff tabs，其他项目按现有文件 tabs 缓存策略明确清理/保留；不要复用跨项目同路径。
- Git status refresh 不隐式清掉 diff tabs。首版建议保留打开时快照，用户点刷新才重读；如该 Change 已不在当前 status，刷新错误提示为 unavailable，不静默切换其他组。
- `file_text_key`、`file_text` 和保存/撤销路由仍针对 `active_draft`；活动 DiffTab 时禁止把编辑键发送到 diff 或终端错误目标。根据现有焦点体系决定只读 diff 的聚焦行为，不能因为差异视图拿不到 Draft 而触发误 fallback。
- `copy_document_reference` 保持普通文件语义：活动 DiffTab 不生成基于 patch 的 source/context；若 diff 目标路径复制功能需保留，另用明确路径动作，不复制 patch 正文。
- diff 不参与 `has_unsaved`、保存队列、文件同步写回和 dirty close confirmation。

## 实施前技术调研结果（2026-12-28）

### 已补查的 UI / 生命周期入口

- `Files.reset` 在项目选择变化时重建文件树状态、保留所有 drafts 并仅保留目标项目的 active draft；新 DiffTab 状态应独立规定跨项目缓存策略，不能让同路径串项目。
- `Files.leave_pane` 递增 `open_serial`、清除 preview/typing 并清空 active draft，但保留普通 tabs；它在切到终端、离开工作台及关闭文档等多条路径被调用。新 DiffTab 隐藏与关闭必须区分：隐藏/切会话不等于关闭 diff tabs。
- `reclaim_documents` 只回收普通文档内容模型，diff payload 不应纳入 Draft LRU；但 diff patch 仍需有明确的数量/字节上限或只保留有限打开项，以免多个大 diff 无界驻留。
- `resume_file_pane` 目前按普通文档最近访问顺序恢复；需要扩展为“最近活动文件工作区标签（文件或 diff）”，并保持已有文件草稿恢复行为。
- `file_pane_visible`、`has_file_tabs` 目前只认 `active_draft` / `drafts`。`ui.rs::desk` 和 `terminal_tabs.rs::file_session_tab` 都依赖这些查询；只开 diff 时需扩展可见性、底部/顶栏 session tab 和 tab overflow 的计数/滚动目标。
- 中央编辑器目前在终端标签栏中是一个“文件编辑器 session tab”，不是每个文件一个全局标签。普通文件子标签在 pane 内；diff 子标签应沿用这一层，不另造桌面级会话 tab。
- `file_text_key` 由 `files/controls.rs` 输入路径调用；当无当前 Draft 时会 fallback 到 `preview_key`。活动 diff 必须被识别为只读并消费编辑键，不能误落到终端或 Markdown preview。Ctrl+Tab 走 workspace `cycle`，其边缘恢复需兼容 diff 活动项。
- AI 路径快捷键在 `input.rs::copy_ai_path_key`，活动文件 pane 且 `files.typing` 时调用 `copy_document_reference`；该函数只从 `active_draft` 取正文。diff 活动态下应保留明确的路径复制（若现有按钮语义），但绝不能把 patch 当正文/selection。
- `git_row` 当前会按 `GitPanel.cancel` token 判定列表点击是否仍对应当前 snapshot；新 diff 请求取消/身份应独立于 status scan 与 index edit，沿用当前“不让 status refresh 取消用户交互”的边界。

### 合成仓库 `--numstat -z` 实验

已用临时 Git 仓库（未触碰项目仓库或真实用户数据）验证：

- `git diff --numstat -z --no-renames` 与 `git diff --cached --numstat -z --no-renames` 输出按 NUL 分隔的记录；单条普通文本记录形如 `added<TAB>removed<TAB>path<NUL>`。
- 文件名含空格、中文时仍可作为第三个 tab 后字段整段保留；不应以空格切 path。
- binary 输出形如 `-<TAB>-<TAB>path<NUL>`，必须映射为 Binary，不得解析成 0。
- 同一路径 staged 与 working 同时修改时，两条命令分别产生各自统计。本实验 staged 是 `1/0`，working 是 `1/1`，证明必须按 Group+Path 匹配。
- `-z` 下路径本身可含制表符/换行时需再核实 Git 格式（标准 numstat 对 rename 会出现额外 NUL 路径）；当前仍传 `--no-renames`。实现 parser 时应以 Git 的 NUL record 规则解析，不把整段按普通行拆分。

### WSL 影响

numstat 是 scan 阶段对 Git 的只读查询，走已有 `git(dir)` / WSL 命令封装，不需调用 `wsl::modified`；后者是打开现存文件 diff 前的 symlink/mtime 检查，不能用于决定 staged/deleted Change 的统计。WSL 上命令失败或输出超限仍应降级为 `Unavailable`，不改变 status 成功结果。

### 尚需实现前确认

- `git diff --numstat -z` 对含 tab / newline 路径、mode-only、submodule 和冲突记录的精确字节形式，需要补齐合成样例或以 Git 文档/源码核对；输出解析不稳时宁可该条统计 unavailable。
- DiffTab payload 的内存上限/淘汰规则，以及 `leave_pane` / project switch 时保留策略应在代码设计前落定。
- 对最终精确修改 symbol 重新按 UID 运行 impact；图谱对部分成员方法返回 UNKNOWN 时以源码调用点复核，不能据空图谱结果判断无调用者。
- 当前工作区现存修改和未跟踪项已不止最初列出的两个路径：`src/terminal_view/answers.rs` 及其他 docs/index/CHANGELOG/`.alma/` 等工作区差异均须先由主会话确认归属；本任务不得覆盖、重置或夹带这些改动。

## 实施前必须补查的技术点

以上“尚需实现前确认”仍是编码前决策门。任务计划文档已新增，技术实验已在临时仓库完成；不代表已开始实现。

## 风险与验证

- 同路径双 Change 是统计错配最高风险：测试必须构造同一文件同时有 staged 和 unstaged 不同改动。
- numstat 输出路径不能按空格切分；需中文、空格、制表符/换行等受 Git quoting 影响的安全用例。
- binary/冲突/统计缺失不得渲染 0。
- active diff 不能误进入普通编辑器的 save/undo/context 流程。
- 异步结果需要包含 project/root/group/tab/generation 校验。
- UI 需要中英文、浅深主题、常规/窄窗口和错误/空差异状态实窗核验。

## GitNexus 预编辑影响结果

已在当前索引上执行：

- `Workspace.view_change` upstream：LOW，两个直接调用者 `open_file_diff` 和 `git_detail`，两个直接模块，无受影响 execution process。
- `Workspace.open_file_diff` upstream：LOW，索引中没有调用者；该空结果不能当作未使用，实施时要用源码调用点核实。
- `Workspace.file_pane` upstream：LOW，索引中没有调用者；源码确认被 `src/ui.rs` 直接调用，图索引遗漏，因此不能依据图结果做安全结论。
- `ChangeList` 有 struct/impl 同名候选，impact 返回 UNKNOWN/ambiguous；实现具体函数前按 UID/文件位置 disambiguate。

没有发现 HIGH/CRITICAL 影响；现有调用点需通过源码确认后再改。
