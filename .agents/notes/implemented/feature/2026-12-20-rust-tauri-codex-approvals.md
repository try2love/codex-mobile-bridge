# Agent Note: Tauri 本机 Codex 审批读取与回应

Status: implemented

## Problem

本机 Codex live 连接已经可以显式恢复、发送文本和停止任务，但 Tauri 仍无法读取当前待审批请求或回送原生审批结果。把审批继续留在旧 Gateway 会恢复桌面 HTTP 入口；把通用的异步问题格式直接当成审批回包又可能把不属于当前请求的内容写入 Codex。

## Decision

`bridge-desktop` 增加 `codexSessionApprovals` 和 `codexSessionRespond` 两个 action。两者都只接受 thread UUID，并要求该 thread 已通过[本机 live 控制](2026-12-20-rust-tauri-codex-live-control.md)显式恢复；命令先调用 `LiveSession::owner`，重新核验 Codex 原生进程、数据目录和 proxy generation，再读取或回应。

`codexSessionApprovals` 只返回 `LiveCodexThread::pending_approvals()` 的已投影请求、thread 和 `ownerVerified:true`，不读取正文、不恢复会话，也不把 async question 或原生事件转成桌面事件。`codexSessionRespond` 只接受 `{thread, requestId, response}`，其中 response 严格是 `{decision}` 或 `{answers}`，拒绝未知字段和异步问题的 `{action, questionId}` 形状；真正的 native decision、当前审批支持范围、问题 ID 完整性和 JSON-RPC ID 类型由 `respond_to_approval` 再次校验。该方法原子消费 pending approval，在原生结果未知时 fail closed，向调用方返回“不会自动重试”，不回退 Gateway、IPC 或 Python。

两个 action 的 Tauri invoke allowlist 同步更新到开发和打包适配器。审批状态仍归 live session 所有，桌面进程退出时连接一起释放；Linux `bridge-cli` 的服务和 HTTP API 不被本切片重新引入桌面。

## Alternatives considered

让 Tauri 读取 Gateway `/api/sessions/{id}` 可以复用网页投影，但会恢复桌面 Gateway 和 HTTP 生命周期，不采用。接受任意 JSON-RPC response 并直接转发能覆盖更多 Codex 版本，却绕过审批 method、available decisions、原始问题 ID 和 owner 检查，不采用。把异步 question 也塞进本切片会引入单独的 skip/submit 回执和 UI 事件状态机，边界不清，明确留给后续切片。

## Consequences

桌面本机审批现在有安全的只读列表和显式 native 回应后端；未恢复、owner 变化、请求过期、未支持决策和未知原生结果均明确失败，不会自动重发。审批请求不会因为普通状态查询而唤醒 Codex，且没有新增 Bridge 管理 socket。异步 question 的独立读取/回答后端见[本机 Codex 异步问题读取与回应](2026-12-20-rust-tauri-codex-async-questions.md)；审批 UI 和 live 事件订阅仍未迁移，当前 action 不能宣称完整工作台能力。

## Testing

Rust Desktop 单测覆盖审批列表/回应拒绝浏览器字段、未恢复时拒绝隐式连接以及 async question 形状拒绝；`bridge-codex` 既有测试覆盖 native approval 的 JSON-RPC ID、决策范围、问题答案完整性和未知结果语义。`cargo fmt --all`、`cargo check -p bridge-desktop --offline`、`cargo test -p bridge-desktop --offline`（24 passed）已通过；真实 Codex 审批仍需 Windows 原生 app-server 验收。
