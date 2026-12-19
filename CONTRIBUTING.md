# Contributing to media-workspace

感谢你有兴趣参与本项目。本仓库目前处于骨架阶段，欢迎围绕以下方向贡献。

## 环境与工具

- 安装 stable Rust（仓库通过 `rust-toolchain.toml` 固定）：https://rustup.rs
- 常用命令：

```bash
cargo fmt --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

## 基本约定

1. **依赖方向**：`domain` 不依赖 `database`/`storage`/UI/HTTP；`desktop`/`server` 只调用 `mw-core`。详见 `docs/decisions/0002-domain-architecture.md`。
2. **错误处理**：跨层错误一律使用 `mw_common::Error` 枚举，不要用字符串传递错误。
3. **测试**：每个 crate 至少一个单元测试；行为变更需补集成测试（内存 SQLite）。
4. **提交**：提交信息建议使用 `type: summary` 风格（如 `feat: ...`、`fix: ...`、`docs: ...`）。
5. **文档**：新增决策请追加到 `docs/decisions/`，编号顺延。

## Pull Request

- 保持 PR 聚焦单一主题；
- 确保 CI 全绿（fmt / clippy / test / build，跨 ubuntu、macos、windows）；
- 涉及 schema 变更时，新增 migration（`sql/sqlite/migrations/NNNN_描述.sql`），不要修改已合并的 migration。

## License

 contributions 将以 Apache-2.0 协议发布（见 LICENSE）。