# 小橘 · Mikan（Windows x64）

这是供本地试用的独立原生插件，不是宿主内置功能。Rust 手绘像素动画，使用 Win32 分层透明窗口，无 WebView、网络请求或额外服务。本工程直接引用仓库的 [Rust SDK](../../../plugin-sdk/README.md)，不参与宿主编译和在线市场构建。只适配 Windows x64，不是 macOS 插件。

## 试用

1. 用与包签名匹配的试用版 CLI-Manager 打开「设置 → 工作区与集成 → 插件 → 本地安装 → 安装插件包…」，选择 `fardock.mikan-0.1.0-windows-x64.fdplug`，核对来源后确认。
2. 开启「小橘」卡片的开关，点击「管理 → 启动」。首次启动小猫在前台窗口所在屏幕右下方，之后沿用上次位置和大小。不用打开终端或登录模型。
3. 左键点击摸摸、拖动挪窝、右键打盹或唤醒。闲置一分钟会自行打盹。动作没有声音。
4. 在「管理」页试试喂小鱼、切换三档大小、召回到当前屏幕。运行期间也可从终端标签右键喂鱼，或点击底部状态栏「小橘」隐藏 / 显示。隐藏只暂停绘制，不结束进程。
5. 点「停止」或「禁用」关闭窗口与进程。应用重开后需手动启动。卸载保留插件独立数据目录中的 `mikan-position.txt`（窗口中心坐标及档位），不写入项目目录。

原生程序以当前用户权限运行，并非沙箱。未配置公钥的普通安装版不能安装这个签名包。不需要替换日常安装，也不要把临时公钥用于正式发行。

## 在仓库根目录重新构建

需要 Python 3.11+、cryptography 和 Windows x64 Rust 工具链。以下从新的 PowerShell 会话运行，输出目录不要复用。重打时生成一次性签名密钥，私钥不落盘；必须重新构建对应的宿主。

```powershell
$pet = 'examples/plugins/desktop-pet'
cargo test --locked --manifest-path "$pet/Cargo.toml"
if ($LASTEXITCODE) { throw '插件测试失败' }
python -B plugin-sdk/plugin.py check $pet
if ($LASTEXITCODE) { throw '清单检查失败' }
$pub = python -B plugin-sdk/plugin.py pack $pet --output target/mikan-local --dev-sign
if ($LASTEXITCODE) { throw '打包失败' }
$env:CLI_MANAGER_PLUGIN_PUBLIC_KEY = $pub
cargo build --locked --bin cli-manager
if ($LASTEXITCODE) { throw '构建失败' }
$env:FARDOCK_HOME = Join-Path $PWD 'target/mikan-local/data'
.\target\debug\cli-manager.exe
```

有左侧扩展屏时可额外运行 `cargo test --locked --manifest-path examples/plugins/desktop-pet/Cargo.toml -- --ignored`，检查真实窗口首次显示与隐藏。手动验收请先拖到另一块屏幕，再停止、启动，检查位置和大小；重启宿主确认插件不会自行运行。
