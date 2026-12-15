# Journal - zhoufucheng (Part 1)

> AI development session journal
> Started: 2026-12-14

---



## Session 1: 建立 FarDock 项目规范与 mini-trellis
<!-- trellis-session: v=3 fp=806c38584ad8850f -->

**Date**: 2026-12-14
**Task**: 建立 FarDock 项目规范与 mini-trellis
**Branch**: `main`

### Summary

按 CLI-Manager 的项目规范机制独立初始化 FarDock。Rust、GPUI、终端与交付约束已收录；迁移选型为调研，尚无桌面实现。
Topics: [.trellis/spec/index.md](../../spec/index.md), [.trellis/research/gpui-migration.md](../../research/gpui-migration.md)

### Git Commits

(No associated commits)


## Session 2: FarDock v1.0.0 Windows 原生工作台本地打包
<!-- trellis-session: v=3 fp=0e9686d91d1b5ba1 -->

**Date**: 2026-12-14
**Task**: FarDock v1.0.0 Windows 原生工作台本地打包
**Branch**: `main`

### Summary

交付 GPUI + ConPTY 多项目终端及两种 x64 包。启动记录只开新进程。16 项测试及便携版真实窗口验证通过；AI 按钮用本地替身测试，未测真实账户与安装流程。构建基线和未覆盖项见 verification.md。
Topics: [.trellis/research/gpui-migration.md](../../research/gpui-migration.md), [docs/功能清单.md](../../../docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md)

### Git Commits

(No associated commits)


## Session 3: FarDock v1.1.0 三栏工作台与项目级供应商
<!-- trellis-session: v=3 fp=6e142a76ec218f47 -->

**Date**: 2026-12-14
**Task**: FarDock v1.1.0 三栏工作台与项目级供应商
**Branch**: `main`

### Summary

按稳定项目 ID 独立实现右键项目操作、两方向分屏、供应商引用、只读文件树与 Git 差异。35 项测试和便携版窗口通过；供应商以替身核对参数，不是在线账号验收。缓存命中正式构建加打包 19.66 秒，边界见 verification.md。
Topics: [docs/功能清单.md](../../../docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md), [.trellis/research/gpui-migration.md](../../research/gpui-migration.md)

### Git Commits

(No associated commits)


## Session 4: FarDock v1.2.0 项目树、主题标题栏与供应商详情
<!-- trellis-session: v=3 fp=e0ba996bec6939ad -->

**Date**: 2026-12-14
**Task**: FarDock v1.2.0 项目树、主题标题栏与供应商详情
**Branch**: `main`

### Summary

空目录与子树跨层拖动不改变磁盘路径、会话身份。v3 工作区在首次写回前备份 v1/v2。正式便携版验证右键操作、拖放和重启、设置详情与项目级切换；43 项测试通过。升级回退及未覆盖项见 README 与 verification.md。
Topics: [docs/功能清单.md](../../../docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md), [.trellis/research/gpui-migration.md](../../research/gpui-migration.md)

### Git Commits

(No associated commits)


## Session 5: FarDock v1.3.0 终端下拉与 Git 双目录树
<!-- trellis-session: v=3 fp=60455f987126df10 -->

**Date**: 2026-12-14
**Task**: FarDock v1.3.0 终端下拉与 Git 双目录树
**Branch**: `main`

### Summary

左上新建目录，右击配置终端，CLI 与 Shell 独立。工作区变更和日志右侧的提交详情共享目录树结构，折叠状态独立。65 项测试通过，便携版核对真实交互；v4 备份及回退见 README，实测边界见 verification.md。
Topics: [docs/功能清单.md](../../../docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md), [.trellis/research/gpui-migration.md](../../research/gpui-migration.md)

### Git Commits

(No associated commits)
