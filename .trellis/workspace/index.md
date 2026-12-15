# 工作区日志

每位开发者在自己的 `<name>/index.md` 中查看日期、活动日志与会话记录。首次使用见 [初始化说明](../../README.md)。脚本维护个人索引的自动区块，每 2,000 行滚动到下一份日志。

确认主题正文已更新，且本次值得记录为里程碑时，在仓库根目录执行（替换示例标题、摘要和主题路径）：

```powershell
python -X utf8 .trellis/scripts/add_session.py --title "里程碑标题" --commit - --summary "已确认的结论与边界" --topic .trellis/spec/index.md --no-commit
```

`--topic` 必须指向真实主题；它只写入链接，不替代正文更新。完成后核对个人索引、日志和链接。同一事件不要重复记录。
