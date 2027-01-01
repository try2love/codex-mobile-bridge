# Agent Note: Tauri 本机 Git 命令

Status: implemented

## Problem

Linux `bridge-cli` 的 Gateway 已有按 Codex 会话 cwd 绑定的 Git 只读 HTTP 路由，但 Tauri 桌面不提供 HTTP 服务。若桌面页面继续依赖 Gateway，或让浏览器提交仓库根目录，就会重新引入已经移除的桌面 Gateway 和跨会话路径读取风险。

## Decision

`bridge-providers` 暴露与 Gateway 共享的有界 Git 只读适配器。Tauri `bridge-desktop` 增加 `gitStatus`、`gitDiff`、`gitHistory`、`gitCommitDetail`、`gitHistoricalDiff` 和 `gitBranches` 六个本机命令；每个请求使用严格的 `deny_unknown_fields` 结构，仅接受 Codex `thread` 及对应查询参数。命令先从当前 Codex home 的索引读取并 canonicalize `thread` provenance，再要求来源是本机 CLI/IDE、cwd 存在，最后在该 cwd 内运行 Git。调用方不能指定 `root`、`cwd` 或绕过会话的路径。

Git 适配器只执行带参数数组的读取命令，保留状态/差异/历史的输出、超时、路径和内容上限；提交详情与历史差异只接受完整对象 ID，分支只枚举本地 heads。符号链接、`.git`、绝对路径、遍历路径、二进制和超大内容按既有 Git 契约处理。桌面不提供暂存、提交、切换分支、删除或任何其他写命令；命令不启动 Gateway、不建立 Bridge 管理 IPC，也不生成 Gateway 日志。

## Alternatives considered

继续让 Tauri 通过 Linux Gateway 的 HTTP 路由读取可以复用网页代码，但要求桌面重新承载服务或增加本机管理通道，与桌面退出即整体退出的边界冲突，因此不采用。接受页面传入仓库根目录实现最少代码，但会让任意已登录页面读取会话之外的本机文件，拒绝。把 Git 写操作一并迁移可以减少前端分叉，但写入需要独立的确认、owner 绑定和未知结果回执契约，本切片先保持只读。

## Testing

- `bridge-providers` Git 单测覆盖状态/差异、历史/提交详情/重命名、历史差异二进制与超大 blob、分支隔离和空历史。
- `bridge-desktop` 测试覆盖六个 action 的未知字段、nil/未知 session、provenance cwd 绑定、浏览器路径拒绝和无 Gateway 日志。
- `tests/rust-git-ui.test.cjs` 验证两份 Tauri adapter 字节一致，并确认六个 action 直接调用 `desktop_action`。
- `cargo test --locked -p bridge-providers -p bridge-desktop`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `node --test tests/rust-git-ui.test.cjs` 通过。

## Consequences

Windows、macOS 和 Linux Tauri 可以在不运行 Bridge Gateway、不使用本机管理 socket 的情况下读取当前 Codex 会话工作区的 Git 状态和历史；Linux `bridge-cli` 的 HTTP 契约继续独立存在。Git 写入、SSH/WSL 工作区和真实用户仓库的原生验收仍未迁移或完成，Python 客户端运行链也尚未整体退役。

## Related decisions

- [Rust 本机工作区 Git 状态与差异读取](2026-12-20-rust-local-git-status-and-diff.md)
- [Rust 本机工作区 Git 历史读取](2026-12-20-rust-local-git-history.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
