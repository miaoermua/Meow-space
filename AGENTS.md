# Agent 协作约定（AGENTS.md）

> 适用于 **Meow（Media Workspace）** 开源仓库。License：**Apache-2.0**。

## 项目定位

Meow 是一个**围绕项目文件夹工作**的本地优先（Desktop-first）数字资产管理工具（DAM），采用 Rust + GPUI 构建。

- 原始文件与管理元数据分离，默认不修改用户原始素材
- 文件内容（Blob）、资产记录（Asset）与历史版本（Version）独立管理
- `apps/desktop` / `poc/gpui-window` 为桌面核心工作台，`apps/server` 为远程基础设施

## 架构与代码规范

1. **依赖方向**：`mw-domain` 不依赖数据库 / UI / HTTP；GPUI 界面层通过 `DesktopAdapter` 调用 `mw-core`，禁止在视图代码中直接散落数据库或存储细节。
2. **错误处理**：统一使用 `mw-common::Error`（UI 层经 `AdapterError` 透传），禁止静默吞掉错误或用假空态掩盖失败。
3. **UI 设计规范（Monochrome Editorial / Swiss Utility UI）**：
   - 严格单色中性灰阶（禁止彩色品牌主色、渐变与重阴影），色彩全部来自 `Theme` 令牌。
   - 字体、间距、圆角与控件尺寸统一引用 `tokens.rs`；数字/哈希/路径使用等宽字体与 `tabular-nums`。
   - 图标统一使用 `poc/gpui-window/assets/icons/*.svg`（Lucide 线性图标），禁止使用 Emoji 或裸 Unicode 字符。
4. **数据库迁移**：涉及 schema 变更时新增 `sql/sqlite/migrations/NNNN_描述.sql`，不修改已合并的历史 migration。

## 提交与验证

- 每次代码提交前需保证本地检查通过：
  - `cargo fmt --check`
  - `cargo clippy --workspace -- -D warnings`
  - `cargo test --workspace`
  - `cargo test --manifest-path poc/gpui-window/Cargo.toml`
- 提交信息建议使用 `type: summary` 风格（如 `feat: ...`、`fix: ...`、`docs: ...`）。
- 推送或发布前请确认不包含本地运行数据（`poc-data/`、`data/`、`*.db`）与敏感环境变量（`.env`）。
