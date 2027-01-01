# 远程调用约定

局域网远程插件的业务接口。A 是主控端（操作的人在这边），B 是被控端（项目和进程在这边）。传输、配对与标签规则见[终端跨层约定](terminal-contracts.md)；本文只管 A 能让 B 做什么、怎么表达。

## 通用规则

- **路径**：A 不接触 B 的真实路径去读写。宿主用 [`Place`](../../../src/remote/place.rs) 的虚拟路径表示「某台主机某个项目下的某个文件」，本机磁盘操作遇到虚拟路径必须改走远程调用，不能落到 `std::fs`。对方给的文件名先经 `Place::child` 校验。
- **调用**：宿主经 [`Link`](../../../src/remote/link.rs) 在后台线程调用，错误用 `link::explain` 转成双语说明。插件侧每组方法一个 `agent/rpc/<组>.rs`，在 `GROUPS` 登记前缀和能力名。
- **权限**：每个方法声明 `View` 或 `Control`，只在 B 端判断；没有声明的一律拒绝。能执行程序、写磁盘、改配置，或能读到共享项目以外内容的，都是 `Control`。
- **能力**：B 在握手时报告能力名（如 `projects.v1`）。A 用 `RemoteHost::supports` 判断，不支持时说明「对方版本不支持」，不显示点了没反应的入口。
- **系统**：B 在握手时报告 `os`，Linux 另带 `distro`（os-release 的 `ID`）。A 校验后随主机记录保存，离线时仍可显示；缺少或不认识的 `distro` 按通用 Linux 处理。
- **路径边界**：`remoteProjectId` 加相对路径定位，B 端解析后必须仍在该项目根内，链接指向外面的拒绝。唯一例外是选目录用的 `project.browse`。
- **并发修改**：读取时带回不透明的 `revision`，写入时带上；不一致返回 `Conflict`，由用户决定，不静默覆盖。
- **密钥**：供应商只传编号和名称，环境变量只传变量名，代理只传去掉账号密码的地址。值可以由 A 写入，不能读回。日志和错误信息里同样不出现。
- **取消**：耗时操作定期检查 `Caller::cancelled`，取消后尽快停下并回收子进程。
- **兼容**：新增字段都有默认值，旧版本对端照常工作；不改已有字段的含义。

## `project.*`（能力 `projects.v1`）

B 有界面时，改动写进 B 的真实项目树（主程序执行，需要用户授权 `workspace.projects.write.v1`）；无界面运行时写插件自己的共享清单。两种情况下 A 看到的接口相同。A 只能看到已共享的项目及其所在目录，A 新建的项目和目录自动共享。

方法全部是 `Control`：配置里的参数和启动命令可能含敏感内容，仅观看的设备没有查看的必要。

| 方法 | 参数 | 结果 |
|---|---|---|
| `project.options` | `{}` | `{options}`，新建表单用 |
| `project.get` | `{remoteProjectId}` | `{project, options}` |
| `project.create` | `{project, cloneOf?}` | `{project}` |
| `project.update` | `{remoteProjectId, revision, patch}` | `{project}` |
| `project.remove` | `{remoteProjectId}` | `{}`，只移除配置记录，不删磁盘文件 |
| `project.folder.create` | `{path, icon?, color?}` | `{}` |
| `project.folder.update` | `{path, patch: {name?, parent?, icon?, color?}}` | `{}` |
| `project.folder.remove` | `{path}` | `{}`，只解散目录，里面的项目移到上一级 |
| `project.browse` | `{path?}` | `{path, parent, entries, roots, truncated}` |
| `project.mkdir` | `{path, name}` | `{path}` |

`project`（读取）：

```json
{
  "id": "p1", "revision": "不透明字符串",
  "name": "后端", "path": "D:\\work\\api", "group": ["工作", "后端"],
  "icon": null, "color": 16711680, "pinned": false,
  "tool": "claude", "shell": "pwsh",
  "args": "--model opus", "startupCmd": "",
  "env": ["HTTP_TIMEOUT", "TOKEN"],
  "proxy": { "mode": "custom", "url": "http://127.0.0.1:7890", "bypass": "localhost", "hasAuth": true },
  "providers": { "codex": null, "claude": "12" }
}
```

- `tool` / `shell` 用现有的工具编号（`remote_tool_key`），可为 `null`。`tool` 只放 CLI，纯终端用 `shell`。自定义 Shell 的编号由 B 在 `options.shells` 里给出，A 原样回传。
- `proxy.mode`：`follow`、`system`、`global`、`direct`、`custom`。
- `providers` 的值是 B 端供应商编号，`null` 表示跟随 B 的默认值。

`project`（创建）与 `patch`（更新）用同样的字段名，`patch` 只带改动的字段；字段给 `null` 表示清空。不同之处：

- `env` 写成 `{"set": {"NAME": "值"}, "keep": ["TOKEN"]}`：`keep` 保留 B 端现有的值，两处都没有的变量删除。创建时 `keep` 只在带 `cloneOf` 时有效，值取自源项目。
- `proxy` 改动时带 `auth`：`"keep"` 保留现有账号密码，或 `{"username", "password"}`，或 `null` 清除。
- `name` 为空时用目录名。`path` 必须是 B 上已存在的绝对路径。
- `cloneOf` 是源项目编号；密钥类内容在 B 端复制，不经过 A。

`options`：

```json
{
  "writable": true, "reason": null,
  "tools": [{ "id": "claude", "label": "Claude Code", "installed": true }],
  "shells": [{ "id": "pwsh", "label": "PowerShell 7" }],
  "providers": { "codex": [{ "id": "3", "name": "团队" }], "claude": [] },
  "supports": ["startupCmd", "env", "pinned"]
}
```

- `writable: false` 时 `reason` 给出原因编号（`not_authorized`：B 尚未授权写项目；`host_outdated`：B 的主程序较旧，没有写入通路），表单只读并说明去哪里授权。
- `supports` 列出这台 B 能保存的可选字段。目前只有启动命令、环境变量和置顶；`proxy`、`providers` 的字段格式已约定但还不能远程修改，两种模式都不报告，A 不显示对应输入项。

`project.browse` 只列目录：`entries: [{name, path, hidden}]`，`roots: [{name, path}]` 是盘符或 `/`、主目录。不给 `path` 时从主目录开始。最多 1000 项，超出时 `truncated: true`。它能看到共享项目以外的目录名，因此只读设备不可用。

目录用从顶层开始的名称数组定位，同级目录不重名。改名后旧路径返回 `NotFound`；目标重名返回 `AlreadyExists`；移进自身或子目录返回 `Conflict`。

项目树有任何变化（包括 B 自己改的）时推送 `workspace.projects_changed`：`{hostId, projects, folders}`，`folders: [{path, icon, color}]` 含没有项目的目录。A 以它为准刷新，不自行推算结果。

B 有界面时，已共享项目的显示信息以主程序为准，由本机桥接请求 `workspace.shared_projects` 同步，不经过网络：

- 询问时返回 `{projectIds, folderIds}`，即已共享且带本机编号的项目和目录。主程序据此只发送这些内容：`{projects: [{id, name, group, tool, icon, color}], pinned, folders: [{id, path, icon, color}], askedFolders, projectWrite}`，不含磁盘路径。`folders` 包括共享项目所在的各级目录；`askedFolders` 是这次询问过的目录编号，其中没有返回的表示已在 B 上删除。
- `projectWrite: true` 表示主程序有写入通路。旧主程序不带它，插件据此报告 `host_outdated`。
- 插件只更新编号相同的记录并按收到的顺序重排；不新增项目，不改磁盘路径，缺少的 `tool`、`icon`、`color` 表示已清除。有变化才推送 `workspace.projects_changed`。
- 主程序在插件连上和工作区版本变化后各同步一次。旧版插件返回错误时忽略。

B 有界面时的写入通路，同样不经过网络：

- 插件发事件 `workspace.project_write` `{requestId, op, …}`，主程序用 `workspace.project_write_result` `{requestId, result | error}` 答复。授权由主程序在每次请求时核对，插件自己的判断只用来提前给出说明。
- 请求里的 `shared` 是已共享的项目和目录编号，主程序拒绝范围以外的目标。
- 改动先落在项目树的副本上，全部成功才替换。修订号用随机密钥计算，A 不能由它反推环境变量的值；主程序重启后旧修订号失效，按 `Conflict` 处理。
- 错误说明会原样显示在 A 上，不能带用户填写的值。
- 还有运行中的终端时，拒绝移除项目或更改它的磁盘路径。

B 启动程序时先在登录环境的 PATH 里找到完整路径，不依赖插件进程自己的 PATH；找不到时错误里写明工具名。

## 启动

`Spawn` 的 `tool` 与项目默认工具一致时，B 按项目自己的配置启动：参数、环境变量、Shell 和启动命令都在 B 端取得，A 不传也不知道其中的密钥。项目的代理和供应商设置还没有应用到远程启动的终端。`resumeNativeId` 用于续聊，只接受该项目自己的历史会话编号。

## 终端流

- 两端的 TCP 连接都关闭 Nagle（`set_nodelay`），一帧的长度和内容一次写出。
- 一个 `O` 帧必须小于宿主的流量窗口（256 KiB），否则永远等不到额度，标签会停住。接回会话的历史按 `OUTPUT_CHUNK` 拆开，每帧带自己末尾的序号；A 也会拆旧版 B 发来的大帧。
- 收发循环里不等待耗时操作，进程检查放到后台，结果走事件通道。已经排队的连续输出合成一帧，不为凑满而等待。

## 会话日志（`telemetry.subscribe_log`）

B 把 CLI 原生日志推给 A，统计和对话模式都从中读取。日志按以下顺序确定：

- Hook 报告过会话编号时以它为准。
- 没有 Hook 时按进程证据找，不改用户的 CLI 配置：Codex 看 rollout 文件被哪个进程打开，Claude Code 读 `<配置目录>/sessions/<pid>.json`。进程必须在该终端的进程树里，会话目录必须在共享项目内。目录和时间只用来缩小范围，不能单凭它们认定；认不准就不推送。
- 定期复查，`/clear`、`/resume` 换了会话时发 `RESET` 帧切换。配置目录遵循 B 登录环境里的 `CODEX_HOME`、`CLAUDE_CONFIG_DIR`。
- 流断开后 A 每隔 2 秒重新订阅，直到标签关闭或 B 回答会话已结束。重新订阅从 `RESET` 帧开始，不会重复计数。

`telemetry.git_branch` 与 `git.*` 用同一套方式找 git，只执行不读工作区文件的命令，因此有过滤器的仓库也能显示分支。

## `usage.*`（能力 `usage.v1`）

| 方法 | 权限 | 参数 | 结果 |
|---|---|---|---|
| `usage.today` | View | `{remoteProjectId, startMs, endMs}` | `{sessions, rows: {模型: [输入, 输出, 缓存命中, 缓存写入]}, tools: {codex?, claude?}, partial}` |

- **来源**：远程标签的「今日项目用量」只用这个结果，不得用 A 本机历史里的数字顶替。
- **时间**：「今日」按 A 的本地时区，由 A 给出起止时间；B 只接受不超过 26 小时的跨度。
- **范围**：B 统计自己的 Codex 与 Claude Code 日志，会话目录必须就是项目根，子目录不算。项目里由 B 本人运行的会话也计入。结果不含路径、会话编号和正文。
- **不完整**：有日志读不了、记录损坏或缺少时间时，`partial` 为 `true`，已读到的照常返回。
- **按工具**：`tools` 是各工具的 Token 合计，与 `rows` 是同一批记录，供信息栏分项显示。旧版 B 不带它，A 说明「对方版本不支持」，不当成 0。
- **费用**：由 A 按本机价格表估算，B 不传价格。
- **读取时机**：窗口在前台，且统计卡片或信息栏的今日用量看得见时每 60 秒读一次，切换项目或重新连上时立即读；离开后取消。B 缓存没有变化的日志。读取失败时 A 保留当天的上次结果；原因直接写在统计卡片里，信息栏放在悬停提示里。

## `system.*`（能力 `system.v1`）

| 方法 | 权限 | 参数 | 结果 |
|---|---|---|---|
| `system.stats` | View | `{}` | `{cpu, memory: [已用, 总量], network: [发送, 接收], disk: [读, 写]}` |

- `cpu` 是百分比，`memory` 是字节，`network` 和 `disk` 是每秒字节数。取不到的项为 `null`。结果只有数字，不含进程、网卡或磁盘名。
- B 在 1 秒内共用同一份结果；距上次采样超过 20 秒时先补采一次，不给出长时间的平均值。
- **信息栏**：前台是远程标签时，信息栏的这些项、分支和今日用量都取自 B；读不到就留空并说明原因，不得用 A 本机的数字顶替。账号额度属于本机账号，远程标签下不显示。
- **读取时机**：窗口在前台且信息栏显示这些项时，资源每 4 秒读一次，分支每 15 秒读一次；切换主机或离开后取消。

## `files.*`（能力 `files.v1`）

| 方法 | 权限 | 参数（另带 `remoteProjectId`） | 结果 |
|---|---|---|---|
| `files.list` | View | `{path}` | `{entries: [{name, folder}], limited}`，只列一层，最多 2000 项 |
| `files.index` | View | `{}` | `{entries: [{path, folder}], limited}`，按名称查找用，最多 10000 项 |
| `files.read` | View | `{path, limit?}` | `{revision}`，内容在正文，最多 5 MiB |
| `files.stat` | View | `{paths}` | `{revisions}`，不存在的是 `null`，读不了的是空串 |
| `files.write` | Control | `{path, revision}`，内容在正文，最多 1 MiB | `{revision}` |
| `files.create` | Control | `{path, name, folder}`，`path` 是上级目录 | `{path}` |
| `files.rename` | Control | `{path, name}` | `{path}` |
| `files.trash` | Control | `{paths}` | `{}` |

- **范围**：路径相对共享项目的根，用 `/` 分隔，空串是根。沿途有链接、解析后落到项目外或 `.git` 里的都拒绝。
- **失败**：文件本身的问题在结果里用 `fault` 返回：`missing`、`unavailable`、`outside`、`unsupported`、`large`、`too_many`、`invalid_name`、`conflict`、`changed`、`write_failed`、`no_trash`。权限、断线和取消仍用 `RpcError`。
- **并发修改**：`revision` 是内容的 SHA-256。写入时与 B 当前内容不一致返回 `changed`，A 保留未保存的内容，由用户决定。
- **删除**：只移到系统回收站。没有回收站接口的系统返回 `no_trash`，不得改成永久删除。
- **A 端**：各本机入口按 `Place::parse` 分流到 `src/files/remote.rs`，界面共用一份。复制、剪切、粘贴、忽略、在资源管理器中显示和用外部程序打开只用于本机文件。

## `git.*`（能力 `git.v1`）

B 用自己电脑上的 git 执行。A 只能指定文件、分支和提交编号，子命令与参数由 B 拼出，不接受任意 git 参数。

| 方法 | 权限 | 参数（另带 `remoteProjectId`） | 结果 |
|---|---|---|---|
| `git.status` | View | `{}` | `{prefix, checkedAt, parts}`，三段：状态、已暂存行数、未暂存行数 |
| `git.diff` | View | `{file, staged}` | `{parts}`，一段 |
| `git.log` | View | `{branch?}` | `{parts}`，引用、工作树、提交记录；还没有提交时没有第三段 |
| `git.commit_files` | View | `{hash}` | `{parts}`，文件标记、行数 |
| `git.stage` / `git.unstage` / `git.discard` | Control | `{file, head, branch, record, checkedAt}` | `{}` |
| `git.commit` | Control | `{branch, head, files: [{path, entry}], message}` | `{hash}` |
| `git.switch` | Control | `{target, head, branch}`，`target` 是 `refs/heads/…` | `{}` |
| `git.create_branch` | Control | `{name, head, branch}` | `{}`，从当前提交新建并切换过去 |

- **原始输出**：查询把 git 的输出原样放进正文，`parts: [{len, clipped, code}]` 依次给出每段的长度、是否截断和退出码。A 用解析本机输出的同一份代码处理，两边不会各有一套规则。每段上限 384 KiB。
- **失败**：仓库本身的问题在结果里用 `fault` 返回：`missing_git`、`no_repository`、`invalid_path`、`filters`、`changed`、`index_update`、`commit_scope`、`commit_state`、`identity`、`commit_failed`、`branch_scope`、`branch_name`、`branch_exists`、`switch_failed`、`discard`、`timeout`、`failed`。权限、断线和取消仍用 `RpcError`。状态已变化时返回 `changed` 而不是 `Conflict`：它与其他几项一样由 Git 面板统一说明，A 收到后重新读取。
- **不执行仓库配置的程序**：查询对仅观看设备开放，所以关闭外部差异、textconv、fsmonitor、分页器、钩子、别名和签名检查，不加载系统与全局配置，禁止一切网络协议。过滤器（`filter.*.clean` 等）关不掉，配置了就拒绝整个仓库。提交、切换分支也不运行钩子，与本机面板的提交相同。
- **范围**：Git 目录固定是共享项目的根目录。仓库根可以在它之上，但状态、差异、记录和提交文件都只限项目目录内；分支名属于整个仓库，会全部列出。工作树不包含该项目时（如 `core.worktree` 指向别处）按「没有仓库」处理。项目以外的其他工作树只给目录名。沿途有链接的文件不读取。
- **并发修改**：暂存类操作带回 `git.status` 给出的原始记录 `record`、`head`、`branch` 和 `checkedAt`（B 的时钟，对 A 不透明），B 重新读取后逐项核对，并要求文件在那之后没有写过。提交带回每个已暂存文件的 `entry`（写法同 `diff-tree --raw`），与暂存区和候选提交都一致才移动分支。
- **放弃改动**：只用暂存区的内容恢复一个已跟踪文件，不动暂存区。未跟踪的文件没有别的副本，不提供删除。核对规则与暂存相同，A 必须先让用户确认。
- **分支**：只在共享项目就是仓库根时可用，否则返回 `branch_scope`，因为切换会改写项目以外的文件。`head`、`branch` 与 B 当前不一致时返回 `changed`；合并、变基等过程中返回 `commit_state`。切换从不强制：会覆盖未提交、未跟踪或已忽略的文件时返回 `switch_failed`，其余改动随切换保留。处于分离状态且当前提交没有任何引用指向时也拒绝，避免丢失提交。只差大小写的分支名视为重名。
- **写工作区文件**：放弃改动和切换分支会额外读取 B 全局配置里的 `core.autocrlf`、`core.eol`、`core.longpaths`，只为写出的换行与用户自己执行 git 时相同。涉及过滤器（如 Git LFS）的文件返回 `filters`，否则写出的会是指针。
- **取消**：查询随时可以取消，git 及其子进程一起结束。改动类一旦开始写入就不再响应取消，避免留下锁或改了一半的文件。一次请求总时限 20 秒；放弃改动和切换分支写文件的时限是 120 秒，A 要等得更久。
- **A 端面板**：当前是远程项目，且 Git 面板或文件树看得见时才读远程。快照只标到它所属项目的文件上，远程分支名只写进远程标签。本机文件变化走 `refresh_local_git`，不触发远程调用；远程只在窗口前台且面板可见时每 15 秒读一次。离线、能力缺失、未共享时不发起调用，状态变化后再读。
