# 升级前备份与回滚（W74-25 部分）

- 触发：`crates/store/src/lib.rs::Store::open` 在旧库 `0 < user_version < 当前 SUPPORTED_VERSION` 时，迁移前执行 `VACUUM INTO`，写入：
  `Backups/pre-migrate-v{旧版本}-{unix_ms}.sqlite`。
- 失败语义：备份失败会阻止迁移并提示“升级前备份失败（未改动资料库）”。
- 已验证：v3 旧库迁移测试留下 `pre-migrate-v3-1797511223783.sqlite`（409,600 B），其 `user_version=3` 且包含旧会议 `legacy-meeting`；迁移后当前库 `user_version=9`。
- 手动回滚：关闭应用 → 把对应 `Backups/pre-migrate-v*.sqlite` 复制到 `Database/shengji.db` → 删除 `shengji.db-wal`、`shengji.db-shm` → 用旧版本启动。原始会议/附件/模型目录未被迁移改写；新 schema 的派生数据随回滚丢弃。
- 限制：尚无应用内“恢复备份”命令/UI；未在干净 VM、标准用户、升级中断和真实用户库上验收；W74-25 仍未完成。
