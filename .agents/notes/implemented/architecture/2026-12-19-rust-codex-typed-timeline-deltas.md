# Agent Note: Rust Codex 类型化时间线事件归约

Status: implemented

## Problem

显式恢复的本机 Codex live session 已能把原生通知转换成会话失效，但原生 turn/item 和文本、命令输出、reasoning 增量仍只触发整页刷新。直接向浏览器转发 JSON-RPC 会把审批请求、工具参数、路径和未知字段带出进程；只缩短轮询又无法约束事件身份、大小和断线后的状态。

## Decision

当前 CLI 与 Windows App 的八份事件定义逐字节相同。按[当前 AI 协议](../simplification/2026-12-28-current-ai-protocols.md)区分回合、条目与正文。回合身份只取自 `turn.id`，开始状态为 `inProgress`，结束状态限于 `completed`、`failed`、`interrupted`，均要求 `items` 数组。条目事件要求外层回合编号、内层条目编号和对应的毫秒时间戳。正文仅取 `delta`，推理另验内容或摘要索引。字段混用会使不同消费者选择不同身份，因此失效唤醒和时间线复用同一解析，待审批只由有效的回合结束事件按回合清理。

`bridge-codex` 在已完成 Windows x64 owner 与 proxy generation 核验的 `LiveCodexThread` 内增加有界 `TimelineReducer`。它只接受匹配 thread UUID、无 JSON-RPC `id` 的以下通知：`turn/started`、`turn/completed`、`item/started`、`item/completed`、`item/agentMessage/delta`、`item/commandExecution/outputDelta`、`item/reasoning/textDelta` 和 `item/reasoning/summaryTextDelta`。turn/item 身份必须存在且有界，文本最多 64 KiB；解析失败、未知方法、错线程和 server request 全部丢弃。归约结果只包含 thread/turn/item 身份、受限类型、文本和状态，不携带原始 params、cwd、路径、工具参数、权限或认证字段。

`LiveCodexThread` 以容量 256 的只读内存窗口保存类型化结果，并通过有界广播唤醒本机 `/events` SSE。SSE 仍发送经过 `timeline::view` 的授权快照，不发送原始 JSON-RPC 或未经投影的 delta；事件唤醒只减少等待下一次状态读取的延迟。generation 改变、连接断开或广播落后时清空窗口并沿用现有 owner-核验的 `thread/read` 失效/恢复路径，不能把内存窗口当作原生 replay 日志，也不自动重放写操作。

本切片不改变审批 `/respond`、发送、停止、模型设置或移动端已有 wire shape；审批请求仍由独立 pending 状态处理。完整 SQLite timeline reducer、跨断线的事件游标 replay、远端 SSH/WSL 事件和真实 Windows 原生延迟验收继续是后续工作。

## Alternatives considered

把全部 app-server 帧透传到网页最接近旧 Python 行为，但会暴露 server request 和内部字段，且把写权限边界交给前端，拒绝。只保留原有 4 秒轮询不增加安全面，却无法在实时 turn 中尽快刷新，作为长期方案不足。把 delta 直接写入 SQLite 可提供重启后的 replay，但需要先定义原生 item 与 rollout 的一致性和回滚语义，当前切片不冒充持久事实，因此暂不采用。

## Testing

- `rust/codex/src/timeline.rs` 的合成测试覆盖 thread/generation 外的过滤、JSON-RPC request 拒绝、未知方法、稀疏身份、文本上限、类型化字段和 256 项窗口。
- `LiveCodexThread` watcher 继续复用现有通知 allowlist、断线清空和 lag 后有界 resync；Gateway `/events` 只在类型化事件到达时提前读取授权快照。
- `cargo test --offline --locked -p bridge-codex -p bridge-gateway`：209 项通过、2 项忽略（共享工作区含现有环境读取切片）。
- 尚未连接真实 Codex daemon，也未把合成测试当作 Windows 原生事件或断线 replay 验收。

## Consequences

实时通知进入 Rust 后先经过明确类型和大小边界，网页不会获得原始 JSON-RPC 或审批授权；已恢复会话的快照可在事件到达后更快刷新。代价是内存窗口不是持久日志，进程重启、广播落后或 owner 改变时必须重新读取权威历史；当前仍不能宣称完成完整 timeline delta、event replay 或远端实时流。旧 Python 事件 reducer 仍作为一次性行为对照，不能由此恢复 Python fallback。

## Related decisions

- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)
- [显式恢复与纯文本发送](2026-12-16-rust-codex-explicit-resume-and-text-send.md)
- [命令与文件审批响应](2026-12-17-rust-codex-live-approval-responses.md)
- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
