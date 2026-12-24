# Context Composition Contracts

实时统计“上下文构成”卡片的前后端约定。实现：`src-tauri/src/features/history/context_composition.rs`（公共计算与命令）、`context_composition/<source>.rs`（各来源解析）、`src/features/history/api/contextComposition.ts`、`src/features/terminal/components/ContextCompositionCard.tsx`。

## 命令

`history_get_context_composition(filePath, claudeConfigDir, codexConfigDir, grokSessionRoot, kimiConfigDir, antigravityConfigDir, source, projectKey)`

- 支持 `claude`、`codex`、`pi`、`grok`、`antigravity`、`opencode`；其他来源直接返回 `unsupported`，不读文件。新增来源需同时改后端 `new_log` 和前端 `SUPPORTED_SOURCES`。
- 文件类来源先经 `validate_session_file_ref` 校验；OpenCode 只接受默认位置数据库的 locator，否则返回 `session_file_outside_history_scope`。
- 响应为 camelCase：`status`（`ready | noRequest | unsupported`）、`coverage`（`full | partial`）、`sessionId`、`model`、`requestAt`、`totalTokens`、`segments[{ kind, tokens, items[{ key?, label, count, tokens }] }]`。
- `items` 最多 8 条，超出部分合并为 `key: "rest"`，此时 `count` 是合并的条目数。有 `key` 时 `label` 为空，由前端翻译；新增 `key` 或 `kind` 必须同步前端白名单和中英文文案。
- 只返回数量、工具/服务器名和路径，不返回、不记录、不持久化提示词正文。

## 计算规则

1. 以主线程最近一次有用量的请求为准，总量口径与“当前上下文”卡片一致，各分段之和必须严格等于它。文本估算只用于分摊。
2. 固定部分（系统提示、工具、MCP、Skills、记忆）用早期请求校准，动态部分（文件、工具结果、会话）按剩余实际用量分摊。不要改成对全部分类统一缩放：长会话会让工具定义虚增约 30%。
3. 没有工具定义记录的日志返回 `partial` 与 `inferred` 分段，不能伪装成完整数据。
4. 文件类来源按增量续读并做小容量 LRU；只消费完整行，文件截断或改写后重新解析。OpenCode 每次只读查询单个会话。

## 各来源规则

| 来源 | 总量 | 工具定义 | 历史还原 |
| --- | --- | --- | --- |
| Claude | input + cache read + cache creation | 有工具快照时 `full` | 沿 `parentUuid` 回溯并补齐同一 `message.id` 的并行工具调用；排除子代理、回退分支和无 `uuid` 的记录；遇 `compact_boundary` 停止，保留段只计一次 |
| Codex | `last_token_usage.total_tokens`（含输出） | 有 `additional_tools` 时 `full`，不随压缩丢弃 | `compacted.replacement_history` 替换历史，`thread_rolled_back` 丢弃对应轮次；内容截止到最后一条模型输出 |
| Pi | input + cache read + cache write | 有系统记录时 `full` | 沿 `parentId` 回溯；压缩从 `firstKeptEntryId` 保留，系统记录继续有效；应用 `context_edit` |
| Antigravity | input + cache read + cache creation | 无，始终 `partial` | 优先读 `transcript_full.jsonl`；`CHECKPOINT` 等后续用量降到前一次的 0.7 以下才替换历史 |
| OpenCode | input + cache read + cache write | 无，始终 `partial` | 完成的 `summary` 消息替换历史；已裁剪的工具输出只计提示语 |
| Grok | `signals.json` 的 `contextTokensUsed` | 无，始终 `partial` | 读 `chat_history.jsonl`；缺少任一文件时为 `noRequest` |

已知限制：

- Grok 的助手与工具字段名来自 CLI 内置类型定义，OpenCode 的压缩与裁剪规则没有本机样本，两者都未用真实数据验证。拿到样本后先核对再改规则。
- Pi 的 MCP 工具没有服务器标记，计入 `tools`。
- Codex 分叉出的子代理会话首个请求就带有父会话历史，`inferred` 可能很小或没有。
- 供应商返回零用量的会话（部分 Pi 会话）为 `noRequest`。

## 前端规则

- 仅当面板激活、卡片可见、来源受支持且非 SSH 时请求；依赖为文件路径、`updated_at`、`file_size` 与手动刷新序号。
- 响应按会话作用域保存，切换 Tab 后旧数据与迟到响应都不能显示。
- 颜色只由 `--term-panel-*` 派生，相邻分类需有明度差；红色留给告警；图例必须始终带文字与占比。
- 版式沿用其他统计卡片：读数行 11px、图例 10px、构成条 6px、圆点 6px，不加大号数字。按钮的字号与行高写在外层容器上，直接写在 `<button>` 上会被 Mantine 的全局 `button { font: inherit }` 覆盖。
- 不使用 SVG `mask` 或 `url(#id)`，否则统计长图导出会失真。
- 旧的卡片顺序缺少 `contextComposition` 时插到 `modelContext` 之后。

## 测试

- `cargo test --lib context_composition`：总量精确、固定部分稳定、分支/压缩/回退、部分覆盖、续读与重写，以及每个来源的专属规则。
- `node --test scripts/contextComposition.test.mjs`：顺序迁移、归一化、前后端来源与 `key` 对齐。
