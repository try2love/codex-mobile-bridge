# Agent Note: Tauri 本机 Codex Skill 目录

Status: implemented

## Problem

Codex Skill 目录原先只在 Linux `bridge-cli` Gateway 的 `/catalog?kind=skills` 路由中可用。Tauri 桌面不再运行 Gateway；如果让网页继续请求 HTTP 或传入 Skill 文件路径，会重新引入服务依赖和跨工作区读取风险，导致本机发送链仍依赖旧 Python/Gateway。

## Decision

`bridge-desktop` 增加 `codexSessionSkills`，复用 `bridge-codex` 的 `SkillCatalogReader`/原生 `skills/list` 解析。请求采用 `deny_unknown_fields`，只接受 `thread`、有界 `query`、`offset`、`limit`、最多 8 个完整 64 位十六进制 `ids` 和 `refresh`。命令先通过 Codex 索引的 provenance 核验会话来源为本机 CLI/IDE 并取得 cwd，再由 Codex 读取同一 cwd 的原生目录；不接受浏览器 root/cwd/path，不读取 token，不启动 daemon/Gateway，不写 Skill 文件。

响应保留 `SkillCatalog` 的只读字段和服务端生成的路径 SHA-256 ID，过滤 disabled/无效条目，按 cwd、搜索和分页返回有限名称、描述、scope、selectedSkills 与错误投影。刷新只影响原生 `skills/list` 的读取参数，不改变配置或工作区。

## Alternatives considered

让桌面复用 Gateway HTTP 可以少写一层 adapter，但会违背桌面退出即整体退出及无 Bridge IPC 的边界，因此不采用。接受客户端提交绝对 Skill 路径可以减少原生目录过滤，但会暴露任意本机文件，拒绝。把 Skill 文件复制到 Bridge 资料目录或允许写入会改变 Codex/外部工具的所有权，本切片保持只读。

## Testing

- `bridge-desktop` 测试覆盖 unknown fields、nil/未知 session、CLI/IDE provenance cwd 绑定、查询控制字符、limit/offset/ID 上限、原生来源和无 Gateway 日志。
- `bridge-codex` 既有 Skill catalog 单测覆盖精确 cwd 过滤、disabled/非法条目、路径哈希 ID、搜索/分页和 selected IDs。
- `tests/rust-skills-ui.test.cjs` 验证两份 Tauri adapter 字节一致，并确认 action 直接调用 `desktop_action`。
- `cargo test --locked -p bridge-desktop codex_session_skills_are_strictly_scoped_and_read_only`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `node --test tests/rust-skills-ui.test.cjs` 通过。

## Consequences

Windows、macOS 和 Linux Tauri 可以在不运行 Bridge Gateway 的情况下读取当前 Codex CLI/IDE 会话的 Skill 目录，并为本机发送保留严格 ID；Linux `bridge-cli` 的 HTTP 目录继续独立存在。Skill 写入、远端 SSH/WSL 目录、真实用户 owner 连接和 Python 客户端运行链仍未整体退役。

## Related decisions

- [Rust 本机 Skill 目录](2026-12-17-rust-codex-skill-catalog.md)
- [Rust 原生 Skill 发送](2026-12-17-rust-codex-skill-send.md)
- [Tauri 本机 Codex live 会话控制](2026-12-20-rust-tauri-codex-live-control.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
