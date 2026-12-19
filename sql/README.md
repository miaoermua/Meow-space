# sql/

SQL 资产目录。当前仅支持 SQLite（见 `docs/decisions/0003-database-selection.md`）。

## 目录

```
sql/
└── sqlite/
    ├── migrations/   # 结构迁移，命名 NNNN_描述.sql（如 0001_init.sql）
    └── seeds/        # 种子数据（当前为空，供后续使用）
```

## 迁移规则

1. 文件名格式：`NNNN_描述.sql`，四位序号递增，合并后**不得修改**已存在的迁移文件。
2. 执行顺序按文件名序号；已执行版本记录在 `schema_migrations` 表，重复执行会自动跳过（幂等）。
3. 迁移 SQL 通过 `include_str!` 嵌入 `mw-database`，随二进制分发，不依赖运行时路径。
4. 新增迁移后，需在 `crates/mw-database/src/migrations.rs` 的 `MIGRATIONS` 常量中追加一项，并保持版本号与文件名一致。

## Seeds

`seeds/` 目前为空。后续种子数据以 `NNNN_描述.sql` 命名，遵循同样的幂等原则。