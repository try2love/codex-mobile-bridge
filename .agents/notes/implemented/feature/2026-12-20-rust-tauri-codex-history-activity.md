# Agent Note: Tauri 本机 Codex 历史活动摘要

Status: implemented

## Problem

Windows Tauri 的 `codexHistory` 只投影用户和助手文本，已经由 `bridge-codex` 有界解析的命令、文件变更和工具调用摘要没有进入本机历史面板。直接暴露原始 rollout payload、diff 或工具参数会扩大数据边界。

## Decision

`codexHistory` 继续只读、按原有会话和分页游标读取；当历史行已有安全 `Activity` 投影时，Tauri 只返回 `kind/title/text` 以及有界的 `output`、状态、退出码、工具名、文件路径与增删计数、命令动作类型。不会返回原始 diff、命令参数对象、工具参数、凭据或未知字段。桌面前端使用 `textContent`/`pre.textContent` 渲染活动摘要，不解析 HTML 或 Markdown；普通历史行保持原有文本渲染。

## Verification

- `cargo test --locked -p bridge-desktop codex_history_projects_bounded_activity_without_sensitive_fields`：1 项通过。
- `node --test tests/rust-local-session-history-ui.test.cjs`：7 项通过，覆盖活动文本、文件摘要和 HTML 字面量安全。
- 本切片不链接 Gateway、不创建 Bridge IPC、不激活 Codex 会话，也不改变历史分页或未知写入策略。

## Alternatives considered

- 返回原始 rollout payload、命令参数或 diff：拒绝，超出历史只读投影边界并可能泄露敏感内容。
- 让 Tauri 重新连接 Gateway：拒绝，违反桌面无 Gateway、无 Bridge IPC 的生命周期约束。
- 只返回合并后的文本：保留为普通行回退，但会丢失已安全解析的活动类型和文件计数，因此采用受限结构化摘要。

## Consequences

Windows Tauri 本机历史可显示已保存的安全活动摘要；完整附件、原始 diff、富文本和远端 SSH/WSL 历史仍未迁移。后续若扩大活动字段，必须继续复用 `bridge-codex` 有界投影并增加敏感字段回归。
