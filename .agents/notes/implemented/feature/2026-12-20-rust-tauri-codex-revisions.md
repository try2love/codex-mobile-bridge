# Agent Note: Tauri Codex 本机修订摘要

Status: implemented

## Problem

桌面会话历史已经支持不透明游标分页，但页面无法在不重新读取正文的情况下判断本机 Codex 索引或某个 rollout 文件是否发生变化。把该判断交给旧 Python 网关会重新引入桌面服务依赖。

## Decision

增加只读 `codexRevisions({threads})` Tauri 命令，复用 Rust Codex 索引的数据库与 rollout 文件摘要。请求最多包含 100 个非空 UUID，响应只返回数据库摘要和按 thread 绑定的摘要；不接受路径、数据库参数、未知字段或隐式会话激活。命令直接读取本机资料，不连接 Codex owner、不启动 Gateway、不绑定 HTTP、不建立 Bridge 命名管道或 Unix socket。

## Alternatives considered

每次刷新都重新读取历史正文会浪费 IO，也无法区分索引变化与目标 rollout 变化，拒绝。让网页提交 Codex home、数据库或 rollout 路径会破坏 provenance 边界，拒绝。复用旧 Python `/api/sessions/diagnostics` 会重新依赖旧运行时，拒绝。

## Testing

- `cargo test --locked -p bridge-desktop codex_revisions_are_bounded_local_read_only_and_strict`：通过。
- 测试覆盖数据库与 rollout 摘要、非空 UUID、未知字段、路径注入、非法类型、空 UUID 和超过 100 个 thread 的拒绝。
- `rust/desktop/frontend/desktop/adapter.js` 暴露 `bridgeDesktop.codexRevisions`；Windows Rust 文档同步更新。

## Consequences

后续桌面历史 UI 可以用固定摘要判断是否刷新，不需要读取正文或启动服务。当前切片只提供本机命令合同，不自动轮询、不改变历史游标，也不开放远程 SSH/WSL 会话。

## Related decisions

- [Tauri 本机 Codex 会话历史](2026-12-20-rust-tauri-codex-session-history.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
