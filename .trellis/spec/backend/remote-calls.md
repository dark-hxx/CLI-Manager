# 远程调用约定

局域网远程插件的业务接口。A 是主控端（操作的人在这边），B 是被控端（项目和进程在这边）。传输、配对与标签规则见[终端跨层约定](terminal-contracts.md)；本文只管 A 能让 B 做什么、怎么表达。

## 通用规则

- **路径**：A 不接触 B 的真实路径去读写。宿主用 [`Place`](../../../src/remote/place.rs) 的虚拟路径表示「某台主机某个项目下的某个文件」，本机磁盘操作遇到虚拟路径必须改走远程调用，不能落到 `std::fs`。对方给的文件名先经 `Place::child` 校验。
- **调用**：宿主经 [`Link`](../../../src/remote/link.rs) 在后台线程调用，错误用 `link::explain` 转成双语说明。插件侧每组方法一个 `agent/rpc/<组>.rs`，在 `GROUPS` 登记前缀和能力名。
- **权限**：每个方法声明 `View` 或 `Control`，只在 B 端判断；没有声明的一律拒绝。能执行程序、写磁盘、改配置，或能读到共享项目以外内容的，都是 `Control`。
- **能力**：B 在握手时报告能力名（如 `projects.v1`）。A 用 `RemoteHost::supports` 判断，不支持时说明「对方版本不支持」，不显示点了没反应的入口。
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
  "supports": ["startupCmd", "env", "proxy", "providers", "pinned"]
}
```

- `writable: false` 时 `reason` 给出原因编号（`not_authorized`：B 尚未授权写项目），表单只读并说明去哪里授权。
- `supports` 列出这台 B 能保存的可选字段；无界面模式没有供应商和代理，A 隐藏对应输入项。

`project.browse` 只列目录：`entries: [{name, path, hidden}]`，`roots: [{name, path}]` 是盘符或 `/`、主目录。不给 `path` 时从主目录开始。最多 1000 项，超出时 `truncated: true`。它能看到共享项目以外的目录名，因此只读设备不可用。

目录用从顶层开始的名称数组定位，同级目录不重名。改名后旧路径返回 `NotFound`；目标重名返回 `AlreadyExists`；移进自身或子目录返回 `Conflict`。

项目树有任何变化（包括 B 自己改的）时推送 `workspace.projects_changed`：`{hostId, projects, folders}`，`folders: [{path, icon, color}]` 含没有项目的目录。A 以它为准刷新，不自行推算结果。

## 启动

`Spawn` 的 `tool` 与项目默认工具一致时，B 按项目自己的配置启动：参数、环境变量、Shell、启动命令、代理和供应商都在 B 端取得，A 不传也不知道其中的密钥。`resumeNativeId` 用于续聊，只接受该项目自己的历史会话编号。
