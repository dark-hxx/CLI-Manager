# CLI-Manager 插件目录：审核、签名与发布

> **只用于旧版程序。** 这里的脚本维护 `plugin-store-v2`，供 加入 v3 之前的构建使用，不再加入新插件。新版读取的 v3 目录和社区插件由 [CLI-Manager-plugins](https://github.com/dark-hxx/CLI-Manager-plugins) 发布。

> **兼容性**：1.5.8 起使用独立目录 plugin-store-v2（索引封套仍是 schema 1）。旧版 plugin-store-v1 不更新、不覆盖。新版首次发布对照旧版签名快照，序号必须递增且保留所有撤销记录；后续对照新版目录。现有工作流的 bootstrap 输入仅用于首次部署目标目录；本机签名流程中 Actions 的 publish、bootstrap 均保持关闭。

在需要运行审核的仓库设置 Actions 仓库变量 `GPUI_CI_ENABLED=true`（未设置时跳过桌面及插件检查）。需要签名发布的仓库还必须单独设置 `PLUGIN_SOURCE_REPOSITORY=owner/name`，要求与工作流所在仓库完全对应。该仓库的 `clim-gpui` 分支负责源码审核和工作流。插件市场通过单独指定的 GitHub 仓库发布 Releases，不需要后台服务，也不在上游或目标仓库运行工作流。修改桌面端市场来源不会更改发布目标。

## 发布目标与迁移

2026-12-27 已将签名快照 [plugins-52073293048-1](https://github.com/dark-hxx/CLI-Manager-plugins/releases/tag/plugins-52073293048-1) 与 [v2 索引](https://github.com/dark-hxx/CLI-Manager-plugins/releases/tag/plugin-store-v2) 原样迁入独立仓库。后续正式发布指定 `repository="dark-hxx/CLI-Manager-plugins"`、`bootstrap=False`，以目标仓库最新已验签序号为准，不从 1 重新编号。

- 本机发布须在启动 Python 前设置环境变量 `PLUGIN_SOURCE_REPOSITORY=源码所有者/仓库名`，并显式指定 `publish.publish(directory, sha, tag, serial, bootstrap, public, repository="owner/name")`，只接受规范的 GitHub 仓库全名，不自动回退到源码仓库。切换到 `dark-hxx/CLI-Manager-plugins` 前，先验证下述迁移条件。发布器检查源码仓库的分支最新提交；不同仓库发布时还要检查目标仓库全名，并将新标签指向该仓库默认分支的当前提交，在发布说明中记录源码仓库和审核提交。
- 迁移现有市场不是 bootstrap。先确认目标有初始提交且不存在冲突标签。核验原 `plugin-store-v2/index.json` 的签名、序号和撤销记录；按条目核验每个包的签名、大小和 SHA-256，以相同标签及文件名原样复制对应的快照。逐项下载比对后，最后创建目标的 `plugin-store-v2`，附上原始索引字节并回读核验。所有 Release 设为预发布且不占 Latest。不要改旧仓库、降低序号、重新签名或迁移签名私钥。待新源完整验证后再切换客户端默认源。
- 已迁移到 v2 的新仓库使用 `bootstrap=False` 继续发布。缺少旧索引时停止，不通过空目录或 bootstrap 绕过防降级检查。

## 当前发布方式（2026-12-26 确认）

个人仓库首发仅包含 Tap Code 0.8.0 / Windows x64。市场使用**本机签名**，不往 GitHub 上传签名私钥。Windows 当前用户 DPAPI 保护的专用密钥在仓库外 `%LOCALAPPDATA%\CLI-Manager\plugin-signing\CLI-Manager-v1.dpapi`，同目录 `market.pub` 与发布变量 `CLI_MANAGER_PLUGIN_PUBLIC_KEY`、桌面构建的 [market.pub](../packaging/market.pub) 一致。该变量只供插件发布工具使用，不再用于桌面构建。DPAPI 文件不能当作可跨机器或跨账户恢复的备份。不得在缺失密钥时自动替换信任根。

操作时核对远端 `clim-gpui` 的发布源码、平台清单与本地输入一致。个人仓库 Actions 仅做构建和审核，关闭 publish 和 bootstrap。独立核验本地未签名包及程序摘要后，在受信任环境中使用 DPAPI 当前用户解密、核对公钥并调用 `store.sign`，私钥不写入明文文件、日志或命令行。按对应审核运行的编号、尝试次数与递增序号命名。使用桌面加载器验证签名产物后，通过 `publish.publish` 上传并回读。首发后必须使用非 bootstrap 模式，对比上一个签名索引；下方 Environment 方案仅供将来另行批准切换，不是当前部署。

## 提交与本地验证

1. 只有 [catalog.json](catalog.json) 明确列出的插件进入市场。默认源码放在 `plugin-store/plugins/<id>/`，已有示例可用 `example` 指向 `examples/plugins/` 下的单层目录，复用同一份源码。清单 ID 必须匹配。原生包可指定非空 `targets` 子集，省略代表三个桌面目标；非原生包只允许 `universal`。每次发布是完整快照，修改插件必须升级 SemVer 版本，不带构建元数据。
2. 提交源码、清单、静态文件、可选的 `locales/` 翻译和原生工程的 Cargo.lock；签名前按源码重新合并翻译并核对包内清单；不提交 .fdplug、构建产物、私钥、验收截图或本地配置。禁止脚本型原生入口、链接文件。下载包上限 32 MiB；所有声明的目标必须构建齐全，拒绝漏包或额外文件。
3. 在个人仓库向 `clim-gpui` 提 PR。审核清单、权限、图像许可、源码及依赖，尤其是原生插件的构建脚本、子进程、文件及网络行为。签名证明包与签名者匹配，不提供沙箱，不证明程序没有恶意行为。

**原生版本限制**：每次发布重新构建所有声明目标。即使源码未改，编译器、链接器或时间戳变化也可能使二进制摘要不同。若与当前在线索引同版本同目标的清单或文件摘要不同，整个快照会拒绝发布，旧索引仍生效。先排查差异，确认后同步提高 `plugin.json` 和 `Cargo.toml` 版本并更新 `Cargo.lock`，再重新审核。只改变 ZIP 压缩方式不影响该检查。自动对比只覆盖当前索引，已下架插件重新上架也应使用新版本。

本地验证当前目录（Windows x64，Python 3.11+、cryptography 和 Rust），在仓库根目录使用新的输出目录：

```powershell
python -P -B plugin-store/test_store.py
python -P -B plugin-store/store.py build --target windows-x64 --output target/store-build
python -P -B plugin-store/store.py sign --input target/store-build --output target/store-demo --run-id 123 --attempt 1 --serial 1001 --demo
$env:PLUGIN_DEMO_DIR = (Resolve-Path target/store-demo).Path
cargo test --locked verify_publisher_output_with_desktop_loader -- --ignored
```

当前仅列出 Windows x64 的 [Tap Code](../examples/plugins/tap-code/README.md)。它依赖 Windows DPAPI，不能把未适配的 Mac 构建作为可用插件发布。[专注标记](plugins/cli-manager.focus/plugin.json) 只作示例。新增目标后需分别在对应平台构建并把声明的完整产物汇入同一输入目录。演练使用一次性密钥，输出 `demo.pub`、`index.json` 和签名包，仅用于隔离验收，不能作为正式市场信任根。

## 可选的 GitHub 托管签名方案（未启用）

- 公开仓库的默认分支需已有[工作流定义](../.github/workflows/plugin-store.yml)，否则 GitHub 不提供 Run workflow 按钮。实际发布必须在已保护的 `clim-gpui` 分支进行。对分支启用必需 PR 和审核；SDK、发布脚本、工作流、撤销清单的改动由受信维护者专门复核。仅使用 GitHub 托管的隔离执行器，不复用来自 PR 的构建缓存。
- 创建 GitHub Environment **plugin-release**，只允许此分支部署，指定必需审核者并禁止自行审批。**配置审核保护后**，把离线保管的 Ed25519 私钥（32 字节 seed，标准 Base64）放进该环境的 Secret `PLUGIN_STORE_PRIVATE_KEY`；不要放在仓库级 Secret。把对应的公钥（原始 32 字节，标准 Base64）设为仓库变量 `CLI_MANAGER_PLUGIN_PUBLIC_KEY`。宿主必须用相同公钥编译，不能运行时替换。签名密钥不进入构建和发布 job。
- 在个人仓库设置变量 `PLUGIN_STORE_REPOSITORY` 为目标仓库全名（`owner/name`），并给独立的发布环境 **plugin-publish** 配置分支与审批保护。同仓库写入使用工作流令牌；跨仓库必须在该发布环境提供仅授权指定目标写入 Releases 的 `PLUGIN_STORE_RELEASE_TOKEN`，确保可读公开源码分支。不要在签名或构建步骤暴露发布凭据。
- 专用的固定索引 Release 需要允许更换单个资产；若仓库设置强制所有已发布 Release 不可变，此模式不适用。不要为发布插件擅自更改仓库保护规则。

## 运行与撤销

在个人仓库 Actions → **Plugin store** → Run workflow，选择 `clim-gpui`。默认只构建、校验并用临时密钥演练。确认需要实际发布时勾选 `publish`，在 `confirm_repository` 再次填写与仓库变量完全一致的目标全名，只有从同仓库 v1 首次建立 v2 时勾选 `bootstrap`。部署审批时核对目标、分支、提交和待签包哈希。PR 不会触发正式签名发布。

- 构建阶段没有签名密钥和写权限。审批后的签名阶段在新执行器比对审批前后的完整包摘要清单并重新验证未签名输入，不执行原生插件。签名只覆盖原始 manifest.json 字节，清单内列出每个文件摘要。
- 发布阶段验证签名及分支最新提交，先创建独立预发布 `plugins-<run_id>-<attempt>`，保留包及索引快照。逐文件下载比对后，再将固定预发布 `plugin-store-v2` 的 `index.json` 指向新快照并回读。两种 Release 都不设为 Latest。固定地址：`https://github.com/<owner>/<name>/releases/download/plugin-store-v2/index.json`。
- 目录封套用标准 Base64 编码 payload 和它的 Ed25519 signature。schema=1，serial=`run_number × 1000 + run_attempt`。最多 256 个目标包，索引最多 4 MiB。保护工作流文件身份和递增序号，旧序号或签名不对会拒绝发布。失败后应从最新分支 **重新运行全部 jobs**，而非仅重跑最后一个 job。
- 撤销时向 [revoked.json](revoked.json) **追加** `{"id":"cli-manager.focus","version":"1.0.0"}` 这样的对象，并移除该版本源码或换为修复版，重新走审核发布。不要删除历史撤销记录。普通回滚以更高版本号重发已核验的源码，不回填低序号索引。
- 快照上传或回读异常不会推进索引。固定索引替换不是原子操作，上传失败时仅在空槽尝试补回旧索引。若状态不明，先比对稳定索引和独立快照签名及序号，必要时在固定 Release 中人工恢复最近核验通过的索引，再以更高序号发布。不要用 bootstrap 强制覆盖现有索引，也不要删除历史快照。密钥泄露时立即停用发布和旧密钥，先制定宿主公钥更换与可信索引迁移方案；本流程不自动轮换密钥。
