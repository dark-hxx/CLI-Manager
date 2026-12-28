# 空工作区首次启动提示导入旧版数据

## Goal

在 GPUI 工作区为空时，即使旧版 CLI-Manager 安装位置或其数据位置变化，也能提醒用户进入已有导入流程，不漏掉迁移入口。

## Requirements

- 仅在 GPUI 工作区为空时触发自动导入提示；已有项目、目录或排序配置时不提示。
- 默认旧版数据目录没有数据库时，在 Windows 下交叉检测旧版 CLI-Manager 的安装位置及其 `data-root.json` 自定义数据根指针；若指针解析到有效数据库则提示并沿用现有预览，若只发现安装线索则提示用户可从现有导入入口选取目录。
- 检测到旧版 CLI-Manager 后显示可导入提示；用户确认后直接进入现有导入流程，不新增另一套目录选择、预览或写入实现。
- 现有导入流程继续负责目录选择、预览、最终确认和写入；用户拒绝提示不写入。
- 保留设置中的手动导入入口。启动检测只读，不做全盘搜索，不自动导入。

## Acceptance Criteria

- [ ] 默认旧版数据目录没有数据库、但 Windows 注册表中存在旧版 CLI-Manager 安装位置时，空 GPUI 工作区显示导入提示；确认后进入现有导入入口并可选取数据目录。
- [ ] 若安装位置旁的 `data-root.json` 指向有效自定义数据根及数据库，则提示可直接打开该根目录的现有导入预览。
- [ ] 默认位置存在旧版数据库时，当前提示和预览流程继续可用。
- [ ] GPUI 工作区已有项目或目录时，即使检测到旧版 CLI-Manager 也不弹自动导入提示。
- [ ] 拒绝提示不写入工作区；手动导入入口仍可用。
- [ ] 自动检测只读且不进行全盘搜索；真实写入仍须经过现有预览和确认。

## Technical Notes

- 启动入口：`src/workspace/reopen.rs::Workspace::offer_legacy_cli_manager_upgrade`；当前工作区空态门槛和默认位置探测都在此流程。
- 默认数据探测：`src/legacy_import.rs::default_database`，目前只检查 `%USERPROFILE%\\.cli-manager\\cli-manager.db`。
- 旧版 Windows 应用以 Tauri identifier `com.cli-manager.app` 标识；自定义数据根指针为 `%LOCALAPPDATA%\\com.cli-manager.app\\data-root.json`（便携版指针位于程序目录），JSON 使用 camelCase `customDataDir` 字段。启动时只读枚举 HKCU 卸载登记，匹配显示名包含 `CLI-Manager` 且登记路径内有普通 `cli-manager.exe` 的安装，再检查其数据指针。依据：`master:src-tauri/tauri.conf.json` 与 `master:src-tauri/src/infrastructure/storage/app_paths.rs`。
- 注册表只读与文件系统探测只用于查找已安装实例的自定义数据根；若只识别到安装但没有可验证数据库，确认后调用现有 `pick_cli_manager_import` 打开目录选择。找到有效数据库时复用 `Confirm::LegacyImport` / `import_default_cli_manager_path`，不创建新导入状态机。
