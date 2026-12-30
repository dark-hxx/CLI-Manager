# 桌面宠物 · Mikan 0.2.0（Windows x64）

独立 Rust 原生插件，沿用 `cli-manager.mikan`，默认宠物为手绘像素小橘。使用 Win32 透明分层窗口，不使用 WebView，不联网。插件包和宠物资源是两种不同的文件：**安装一次 .fdplug，之后在宠物菜单中换装，不用为每只宠物重编插件或主程序。**

## 安装或升级

1. 在支持本地开发者模式的普通版中打开「设置 → 工作区与集成 → 插件 → 本地安装 → 开发者与信任…」，确认开启开发者模式。仅使用自己信任的原生包；插件以当前用户权限运行，没有沙箱。
2. 若正在运行旧版小橘，先停止。返回「本地安装 → 安装插件包…」，选择 `cli-manager.mikan-0.2.0-windows-x64.fdplug`。同来源 0.1.0 可直接升级，位置与大小保留。原试用版签名和本地未签名包不能混用，换来源需先卸载旧插件。
3. 打开卡片开关，点「管理 → 启动」。应用重启不会自动启动插件。关闭开发者模式会停止并禁用未签名原生插件。

## 换宠物

- **网站下载**：右键宠物 →「导入 Codex 宠物…」，选择 ZIP，无需解压。也可在插件「管理」中点「导入 Codex 宠物」。不要把 ZIP 当作 .fdplug 安装。
- **已经解压**：选择文件夹里的 `pet.json`，旁边保留清单中指定的 WebP。适合旧版自定义数据目录。
- **自动发现**：每次打开右键菜单或「管理 → 选择宠物」时，按来源列出本地副本、系统用户目录下 `.codex/pets/<id>/`、`.cli-manager/pets/installed/codex.<id>/<版本>/` 内的 Codex 宠物。外部目录只读；仅选择某项时解码该精灵图。插件启动时恢复上次选择，源缺失时回到小橘。
- **移除**：选择导入的宠物，右键选「移除此宠物…」并确认。只删插件内部副本。重复导入本地同 ID 包需要确认替换，校验失败不覆盖旧包。插件卸载保留独立存储下的 `pets/`、`current-pet.txt` 和 `mikan-position.txt`。
- **交互**：左键摸摸、拖动换位置、右键打盹/唤醒或切换三档大小，闲置一分钟打盹。管理页支持召回、喂鱼与显隐；也可在终端标签右键喂鱼，状态栏「桌宠」控制显隐。隐藏会暂停绘制，停用才退出进程。外部精灵图用成功动画回应喂鱼和摸摸，不套用小橘的鱼形绘制。

## 兼容范围

- 只支持 Codex 格式，不支持 `.clipet`。清单需包含 `id`、`displayName`、`spritesheetPath`。精灵图是静态 WebP，8 列，每格 192 × 208；`spriteVersionNumber` 缺省或 1 为 1536 × 1872，2 为 1536 × 2288。按原版的 260 ms 帧间隔、逐行动画范围和 92% 留白绘制。
- ZIP 可带外层文件夹；只能有一个 pet.json，图片之外的附加文件会被拒绝。最多 25 MiB、40 项、4 层、展开总量 30 MiB；JSON 64 KiB、单图 20 MiB。仅保存验证过的 JSON 与关联 WebP，不将压缩包直接解压到磁盘。每个来源最多列出 128 项。
- **可选状态联动**：带 `agentActivity` 扩展的宿主，启用插件后在「管理」打开「分享智能体状态」。只使用存活终端的 Hook 状态，等待优先于失败、工作、完成、空闲；不读终端内容、不猜测输出。没有事件的普通终端不提供状态。旧宿主仍可换宠物，但不会发送状态。详细协议见[本地插件说明](../../../docs/本地插件.md#进程与通信)。

## 在仓库根目录重新构建

需要 Python 3.11+ 和 Windows x64 Rust 工具链。以下命令只构建插件，无需重编宿主，输出位置不要有同名包。

```powershell
$pet = 'examples/plugins/desktop-pet'
cargo test --locked --manifest-path "$pet/Cargo.toml"
if ($LASTEXITCODE) { throw '插件测试失败' }
python -B plugin-sdk/plugin.py check $pet
if ($LASTEXITCODE) { throw '清单检查失败' }
python -B plugin-sdk/plugin.py pack $pet --output target/mikan-local --target windows-x64
if ($LASTEXITCODE) { throw '打包失败' }
```

有左侧扩展屏时可额外运行 `cargo test --locked --manifest-path examples/plugins/desktop-pet/Cargo.toml -- --ignored`，检查真实窗口首次显示与隐藏。手动验收请先拖到另一块屏幕，再停止、启动，检查位置和大小；重启宿主确认插件不会自行运行。
