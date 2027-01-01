# Agent Note: Tauri 本机工作区命令

Status: implemented

## Problem

旧工作区文件列表、元信息和文本预览只通过 Linux `bridge-cli` Gateway 的 HTTP 路由提供。Tauri 桌面不再运行 Gateway；若继续让桌面页面请求 HTTP，或接受页面提交的本机目录，就会重新引入已移除的服务生命周期和跨会话文件访问边界。

## Decision

`bridge-providers` 复用经过审计的 workspace provider，提供只读 `list`、`info` 和 `preview`。Tauri `bridge-desktop` 暴露 `workspaceList`、`workspaceInfo` 和 `workspacePreview` 三个严格命令，使用 `deny_unknown_fields` 请求结构，只接受 Codex `thread` 与相对查询参数。命令先从当前 Codex home 的索引解析并 canonicalize thread provenance，要求来源是本机 CLI/IDE 且 cwd 仍是普通目录，然后把该 cwd 交给 provider；页面不能传入 `root`、`cwd` 或其他绝对路径作为工作区选择。

provider 在每次读取前后核验目录对象身份，拒绝符号链接、Windows 重解析点、绝对路径、反斜杠、盘符、`.`/`..`、控制字符和仓库外目标。目录列表限制搜索长度、分页和返回字段；文件预览只打开普通文件，最多读取 512 KiB，UTF-8 文本（含 BOM）返回 `text`，二进制、非法 UTF-8 或超大文件只返回有界元信息。命令不启动 Gateway、不建立 Bridge 管理 IPC、不写入工作区，也不提供下载或文件修改能力。

## Alternatives considered

让 Tauri 通过 Linux Gateway 复用 HTTP 工作区路由需要桌面重新承载服务或增加本机管理通道，与桌面退出即整体退出的边界冲突，因此不采用。接受浏览器传入的仓库根目录可以减少一次 provenance 查询，但会允许已登录页面读取当前会话之外的文件，拒绝。直接返回文件内容或提供下载会扩大敏感文件暴露面，本切片只保留有界文本预览，图片、PDF、下载和写入另行设计。

## Testing

- workspace provider 单测覆盖列表/元信息、排序/隐藏过滤、路径遍历和绝对路径拒绝、符号链接/重解析点、BOM 文本、二进制、非法 UTF-8、超大内容及目录身份变化。
- `bridge-desktop` 测试覆盖 `workspaceList`/`workspaceInfo`/`workspacePreview` 的严格字段、nil/未知 session、Codex provenance cwd 绑定及无 Gateway 日志边界。
- `tests/rust-workspace-ui.test.cjs` 验证两份 Tauri adapter 字节一致，并确认三个 action 直接调用 `desktop_action`。
- `cargo test --locked -p bridge-providers -p bridge-desktop`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `node --test tests/rust-workspace-ui.test.cjs` 通过。

## Consequences

Windows、macOS 和 Linux Tauri 可以在不运行 Bridge Gateway、不使用本机管理 socket 的情况下浏览当前 Codex CLI/IDE 会话 cwd 的受限目录并查看文本；Linux `bridge-cli` 的 HTTP 工作区契约继续独立存在。文件写入、下载、图片/PDF、SSH/WSL 工作区和真实用户工作区的原生验收仍未完成，Python 客户端运行链也尚未整体退役。

## Related decisions

- [Rust 本机工作区文本预览](2026-12-18-rust-local-workspace-text-preview.md)
- [Tauri 本机 Git 命令](2026-12-20-rust-tauri-local-git-commands.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
