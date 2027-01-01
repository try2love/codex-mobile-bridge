# Agent Note: Rust Codex 原生事件只读失效

Status: implemented

## Problem

显式恢复的 Windows Codex live session 原先只在每次 API 读取时核验运行状态。Rust 的 `/api/updates` 只轮询 Codex 数据库与 rollout revision，原生 app-server 的 turn/item 通知不会唤醒现有 session 订阅。直接把原生 JSON-RPC 消息转发到浏览器会暴露 payload 和 server request，并混淆只读历史与权限写入。

## Decision

`PendingCodexThread::prepare` 在连接现有 app-server 后、读取预检及可能执行 `thread/resume` 前建立有界广播订阅，将接收器随连接交给 `LiveCodexThread`。只有已显式恢复并完成 owner 验证的 live session 才启动事件消费者。

事件消费者要求 proxy generation 精确匹配，并且 `params.threadId` 可解析为该 session 的 thread UUID。只读失效 allowlist 对应旧 Codex reducer 的状态通知：thread close/status/settings/goal、turn plan/start/completion、token usage、error、item start/completion 与文本/命令输出 delta。通过过滤的只读状态事件只触发现有 session 更新订阅，不转发原始方法或 payload；100ms 合并连续通知以限制刷新频率。带 JSON-RPC `id` 的请求帧不进入只读失效 allowlist。经独立类型化投影后，命令和文件变更审批使用 thread-scoped pending 状态及专用 `/respond`，不把原始审批载荷转发到浏览器；权限、输入、计划、MCP 等其他 server request 仍不可回答。

Codex app-server 广播落后时，消费者先失效本 session，再通过现有 owner 核验做只读 `thread/read`；重同步最多每 15 秒一次。连接断开或 generation 不匹配时失效并停止消费者。消费者只持有 live session 的弱引用，避免后台任务延长 gateway session 生命周期。Gateway 注册或移除 live session 时也失效对应 session。`Updates` 增加容量 64 的 session invalidation 广播；精确匹配的 session 订阅收到原有 `{changed, unavailable}` 格式，接收端落后时只标记当前订阅的 session spec 重新读取。数据库与 rollout revision 轮询继续保留以发现外部修改。

此切片只提供 session 级只读失效，不是完整原生事件 reducer：timeline 增量 item 与断线 event replay 尚未迁移。命令/文件审批的 pending 与一次性响应由 [审批响应记录](2026-12-17-rust-codex-live-approval-responses.md) 管理，不归只读失效状态所有。现有 `/api/updates`、HTTP 与移动端协议保持不变。

## 当场审计

- [桌面事件总线](2026-11-30-desktop-event-bus.md)继续持有 UI 失效与订阅语义；本实现复用现有 `/api/updates`，不传输 native event payload。
- [Gateway 更新订阅](2026-11-30-gateway-update-subscriptions.md)继续持有 revision polling 与订阅认证；本篇仅增加有界、按 session 隔离的运行态失效。
- [Codex 被动观察](2026-12-16-rust-codex-passive-observation.md)仍规定普通 GET 不 resume、不写入；[显式恢复与发送](2026-12-16-rust-codex-explicit-resume-and-text-send.md)仍规定 Windows owner、turn 和回执边界。观察请求不会启动 live watcher。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)继续要求保留原始 source/provider/cwd；notification thread ID 不作为 owner 或写入授权。
- [命令与文件审批响应](2026-12-17-rust-codex-live-approval-responses.md)在原生响应前再次核验 live owner，并按 thread、generation、request ID 与 turn 管理 pending；这里的事件失效回调只通知既有订阅。
- [整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续要求审批原生 request ID 一次性消费、跨平台 owner proof 与完整断线恢复。SSH、WSL 和 VNT 通道不由此变更。

## Alternatives considered

把所有 app-server JSON-RPC 帧转发到浏览器可能泄露审批参数、未支持的输入请求和内部字段，也会让 UI 成为原生协议消费者。把轮询间隔缩短只能增加 SQLite/HTTP 负担，仍不提供明确的事件边界。按状态通知触发既有只读 GET 保持浏览器协议不变；有写入能力的审批请求由独立 adapter 处理。

## Testing

Linux 文件系统中的 Rust workspace 测试通过，包含线程/generation/allowlist 过滤、只读状态通知 debounce、断线结束、广播 lag 后有界重同步、session 更新索引隔离及 invalidation 广播。命令/文件审批及其测试范围见[审批响应记录](2026-12-17-rust-codex-live-approval-responses.md)。测试使用合成事件，不连接真实 Codex 会话；未验证真实 Windows App/CLI 的原生事件行为，也未完成 timeline 实时 delta 或断线续传验收。

## Consequences

打开已恢复的 Windows Codex 会话时，允许的 app-server 状态通知会唤醒现有 `/api/updates` session 订阅并触发只读刷新；其他线程、JSON-RPC server request、未恢复会话和非 Windows owner proof 不因此获得能力。现有 `/events` 快照轮询保持不变，性能和端到端事件延迟仍需真实 Windows 测试测量。
