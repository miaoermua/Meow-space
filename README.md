# Meow-space
Manage Everything, Organize Work.

一个以 Rust 编写的媒体素材管理工作区（monorepo 骨架，第一轮 Coding 任务）。

> 状态：骨架阶段。仅打通「Desktop / Server → Core → Application → Domain / Database / Storage」的最小调用链，不含任何业务功能实现。

## 目标（概要）

为个人/小团队的媒体素材（图片、视频、音频等）提供统一的资产登记、文件存储管理与查询能力。桌面端与 HTTP 服务共用同一套 Core 逻辑。

## 仓库布局

```
media-workspace/
├── Cargo.toml            # Cargo Workspace（resolver = "2"）
├── apps/
│   ├── desktop/          # 桌面端最小二进制（第一轮不引入 GPUI）
│   └── server/           # axum HTTP 服务（/health, /api/v1/assets）
├── crates/
│   ├── mw-common/        # Id、时间包装、统一错误、日志初始化
│   ├── mw-domain/        # Asset / Blob / AssetVersion / StorageLocation + 业务规则
│   ├── mw-database/      # rusqlite、迁移执行、Repository trait 实现
│   ├── mw-storage/       # 存储抽象 trait + 本地文件系统实现
│   ├── mw-application/   # 用例层：CreateAsset / GetAsset / ListAssets
│   └── mw-core/          # 组合层，Desktop 与 Server 共用的统一 Core API
├── sql/
│   ├── sqlite/migrations/  # 0001_init.sql 等
│   └── sqlite/seeds/       # 空目录，供后续种子数据使用
└── docs/                 # 产品 / 架构 / 数据库 / 开发 / API / 决策记录
```

## 依赖方向

```
apps/desktop ─┐
              ├─→ mw-core → mw-application → mw-domain
apps/server ─┘              ↘ mw-database / mw-storage（实现 trait）
                             所有层可依赖 mw-common
```

约束（详见 `docs/decisions/0002-domain-architecture.md`）：

- `mw-domain` 不依赖 database / storage / UI / HTTP；
- 业务层通过 Repository trait 访问数据，不直接暴露 rusqlite 类型；
- 错误统一使用 `mw_common::Error` 枚举。

## 快速开始

```bash
cargo build --workspace
cargo test --workspace
cargo run -p desktop        # 创建并查询一个示例 Asset
cargo run -p server         # 默认监听 127.0.0.1:3000
```

server 启动后：

```bash
curl http://127.0.0.1:3000/health
curl http://127.0.0.1:3000/api/v1/assets
```

## 开发

- 代码规范：`cargo fmt`、`cargo clippy --workspace -- -D warnings`
- 详见 `docs/development/`（setup / conventions / testing）。

## License

MIT，见 [LICENSE](LICENSE)。贡献方式见 [CONTRIBUTING.md](CONTRIBUTING.md)。