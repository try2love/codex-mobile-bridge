# Agent Note: Tauri 桌面直读本机 Codex 会话索引

Status: implemented

## Problem

桌面移除 Gateway 后，原有会话列表仍依赖 `/api/sessions`，Windows Tauri 只能显示身份摘要，无法观察本机 Codex 已保存的 CLI/IDE/Desktop 会话。Rust `bridge-codex` 已有 SQLite 索引读取和分页实现，但没有直接暴露给 Tauri 页面。

## Decision

Tauri 增加 `codexSessions` 本机只读命令，直接使用所选 `CODEX_HOME` 的 Rust 索引读取器。请求只允许查询文本、偏移和归档标志；服务端限制查询长度、偏移范围和 20 条桌面页大小，不接受 cwd、provider、数据库路径或任意文件。通用 `Search` 和 HTTP/远端请求形状保持不变，`Index::list` 继续使用 100 条默认页，桌面通过索引适配器的 `sessions_page` 使用 20 条，不扩大共享客户端 API 或 helper wire schema。返回的会话保留原始 thread ID、owner 来源、provider、cwd 和更新时间，不启动 app-server、daemon、Gateway 或远端 helper。

桌面概览默认不查询索引；用户提交搜索后按标题或工作目录过滤本机 Codex 索引，可选择仅查看归档会话，并按每页 20 条加载更多。新查询重置历史面板和页偏移；加载更多沿用同一查询/归档范围，合并时按 thread ID 去重，数据代际变化后丢弃迟到响应。列表只展示索引元数据，读取失败明确显示，不回退 Python/Electron 或伪造空会话。历史正文由[Tauri 桌面显式读取本机 Codex 会话历史](2026-12-20-rust-tauri-codex-session-history.md)独立读取；恢复、发送和实时事件仍由后续独立切片承接。

## Alternatives considered

继续调用桌面 Gateway HTTP 会重新引入服务生命周期，不采用。直接扫描 rollout 文件会绕过 SQLite 的来源和归档边界，不采用。把页大小加入共享 `Search` 类型会改变 HTTP 与远端 helper 的序列化形状；桌面只在本机索引适配器中选择 20 条，保留既有 100 条通用默认值。让读取命令启动 Codex daemon 可以覆盖缺少索引的机器，但违反被动读取和不唤醒运行时规则，不采用。

## Consequences

Windows Tauri 可以在没有 Gateway、HTTP listener 或 app-server 的情况下按需发现、搜索并分页读取本机已保存会话的元数据，归档结果与活跃会话隔离。索引缺失、损坏或查询失败时保持明确错误；此切片不提供历史正文或任何写操作，也不宣称完成 CLI/IDE 会话控制迁移。

## Testing

合成 SQLite 测试覆盖搜索标题/工作目录、页大小 20、偏移续页、归档隔离及非法输入拒绝。Node UI 测试覆盖显式搜索、筛选传参、分页去重及旧视图响应丢弃；历史相关回归见[Tauri 本机 Codex 会话历史](2026-12-20-rust-tauri-codex-session-history.md)。测试不连接真实 Codex 进程或读取真实会话。

WSL Linux ext4 `cargo test --offline --locked --workspace` 通过：357 项通过、1 项忽略；`cargo fmt --all -- --check` 通过，Clippy 使用既有 `dead_code` 和 `clippy::collapsible_if` 例外后通过。三个相关 Node UI 测试文件 13 项通过；`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 通过。Windows x64 包事务 `.local/windows-preview/20261220-071020-730/record.json` 已原位安装；关闭主窗口后进程退出、重开后无 TCP listener。安装版没有点击列表入口，真实用户索引与历史未读取。
