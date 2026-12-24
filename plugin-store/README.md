# FarDock 插件目录：审核、签名与发布

本目录和 [SDK](../plugin-sdk/README.md) 同属 `GAMPA228/FarDock`。不需要后台服务。市场的下载地址是这个仓库的独立 GitHub Releases；未部署之前，在线入口不能代替本地目录。上游仓库不执行本工作流。

## 提交与本地验证

1. 用 SDK 在 `plugin-store/plugins/<id>/` 创建源码。一个 ID 对应一个插件目录，版本号用 SemVer，不带 `+build`。示例：[专注标记](plugins/fardock.focus/plugin.json)。每次发布都是当前源树的完整快照；修改插件必须升级版本，旧发布的文件不会被覆盖。
2. 提交源码、清单、静态文件、可选的 `locales/` 翻译和原生工程的 Cargo.lock；签名前按源码重新合并翻译并核对包内清单；不提交 .fdplug、构建产物、私钥、验收截图或本地配置。禁止脚本型原生入口、链接文件。下载包上限 32 MiB；原生插件要能构建 Windows x64、macOS arm64 与 macOS x64 三个目标。
3. 在个人仓库向 `clim-gpui` 提 PR。审核清单、权限、图像许可、源码及依赖，尤其是原生插件的构建脚本、子进程、文件及网络行为。签名证明包与签名者匹配，不提供沙箱，不证明程序没有恶意行为。

**原生版本限制**：每次发布重新构建所有目标。即使源码未改，编译器、链接器或时间戳变化也可能使二进制摘要不同。若与当前在线索引同版本同目标的清单或文件摘要不同，整个快照会拒绝发布，旧索引仍生效。先排查差异，确认后同步提高 `plugin.json` 和 `Cargo.toml` 版本并更新 `Cargo.lock`，再重新审核。只改变 ZIP 压缩方式不影响该检查。自动对比只覆盖当前索引，已下架插件重新上架也应使用新版本。

本地验证声明式包仅用 Python 3.11+ 和 `cryptography`，在仓库根目录使用新的输出目录：

```powershell
python -P -B plugin-store/test_store.py
python -P -B plugin-store/store.py build --target universal --output target/store-build
python -P -B plugin-store/store.py sign --input target/store-build --output target/store-demo --run-id 123 --attempt 1 --serial 1001 --demo
$env:PLUGIN_DEMO_DIR = (Resolve-Path target/store-demo).Path
cargo test --locked verify_publisher_output_with_desktop_loader -- --ignored
```

当前示例只有声明式插件。若新增原生插件，必须在各平台分别构建 Windows 和 Mac 包并把完整产物汇入同一输入目录（`--target windows-x64`、`darwin-arm64`、`darwin-x64`）。签名前严格核对文件集、来源模板、静态载荷、结构、目标和文件摘要。演练签名只在内存生成一次性密钥，输出 `demo.pub`、`index.json` 和签名包。按[本地插件说明](../docs/本地插件.md)在隔离数据目录把 `demo.pub` 内容添加到「开发者与信任」验证本地安装（不改变市场信任根）。此步骤不联网发布，不能用作正式密钥管理。

## 正式发布的前置条件（维护者手动配置）

- 公开仓库的默认分支需已有[工作流定义](../.github/workflows/plugin-store.yml)，否则 GitHub 不提供 Run workflow 按钮。实际发布必须在已保护的 `clim-gpui` 分支进行。对分支启用必需 PR 和审核；SDK、发布脚本、工作流、撤销清单的改动由受信维护者专门复核。仅使用 GitHub 托管的隔离执行器，不复用来自 PR 的构建缓存。
- 创建 GitHub Environment **plugin-release**，只允许此分支部署，指定必需审核者并禁止自行审批。**配置审核保护后**，把离线保管的 Ed25519 私钥（32 字节 seed，标准 Base64）放进该环境的 Secret `PLUGIN_STORE_PRIVATE_KEY`；不要放在仓库级 Secret。把对应的公钥（原始 32 字节，标准 Base64）设为仓库变量 `CLI_MANAGER_PLUGIN_PUBLIC_KEY`。宿主必须用相同公钥编译，不能运行时替换。签名密钥不进入构建和发布 job。
- 专用的固定索引 Release 需要允许更换单个资产；若仓库设置强制所有已发布 Release 不可变，此模式不适用。不要为发布插件擅自更改仓库保护规则。检查 Actions 能授予最终发布 job 的 `contents: write`。

## 运行与撤销

在个人仓库 Actions → **Plugin store** → Run workflow，选择 `clim-gpui`。默认只构建、校验并用临时密钥演练。确认需要实际发布时勾选 `publish`，仅首次建立固定索引时勾选 `bootstrap`。部署审批时核对分支、提交和待签包哈希。PR 不会触发正式签名发布。

- 构建阶段没有签名密钥和写权限。审批后的签名阶段在新执行器比对审批前后的完整包摘要清单并重新验证未签名输入，不执行原生插件。签名只覆盖原始 manifest.json 字节，清单内列出每个文件摘要。
- 发布阶段验证签名及分支最新提交，先创建独立预发布 `plugins-<run_id>-<attempt>`，保留包及索引快照。逐文件下载比对后，再将固定预发布 `plugin-store-v1` 的 `index.json` 指向新快照并回读。两种 Release 都不设为 Latest。固定地址：`https://github.com/GAMPA228/FarDock/releases/download/plugin-store-v1/index.json`。
- 目录封套用标准 Base64 编码 payload 和它的 Ed25519 signature。schema=1，serial=`run_number × 1000 + run_attempt`。最多 256 个目标包，索引最多 4 MiB。保护工作流文件身份和递增序号，旧序号或签名不对会拒绝发布。失败后应从最新分支 **重新运行全部 jobs**，而非仅重跑最后一个 job。
- 撤销时向 [revoked.json](revoked.json) **追加** `{"id":"fardock.focus","version":"1.0.0"}` 这样的对象，并移除该版本源码或换为修复版，重新走审核发布。不要删除历史撤销记录。普通回滚以更高版本号重发已核验的源码，不回填低序号索引。
- 快照上传或回读异常不会推进索引。固定索引替换不是原子操作，上传失败时仅在空槽尝试补回旧索引。若状态不明，先比对稳定索引和独立快照签名及序号，必要时在固定 Release 中人工恢复最近核验通过的索引，再以更高序号发布。不要用 bootstrap 强制覆盖现有索引，也不要删除历史快照。密钥泄露时立即停用发布和旧密钥，先制定宿主公钥更换与可信索引迁移方案；本流程不自动轮换密钥。
