# Agent Note: Rust 事件快照使用原生失效唤醒

Status: implemented

## Problem

Rust 网关的本机 `/api/sessions/{id}/events` 已经只返回脱敏时间线快照，但即使显式恢复的 Codex 会话收到原生状态通知，事件流仍固定每四秒重新读取一次历史。这样会增加空闲读取延迟，原生通知已经经过线程与 owner 过滤却没有传到快照读取层；直接把 JSON-RPC payload 转发到网页又会泄露审批和内部字段。

## Decision

事件快照流订阅网关现有的 session invalidation 广播。收到匹配 thread 的失效或广播 lag 后立即开始下一次安全历史读取；其他 thread 的失效只被忽略，广播关闭时结束该流。四秒定时器仍保留作为没有原生通知来源时的有界兜底，SSE 的 `state`/`logout` wire shape 不变。订阅只消费 UUID，不暴露原生方法、参数、请求 ID 或正文，并沿用 `/api/events` 原有登录复查和快照脱敏。

## Alternatives considered

把原生 app-server 通知原样转发成新的浏览器事件可以减少一次历史读取，但会暴露 server request、审批参数和内部字段，也会让网页依赖原生协议，故不采用。

完全删除四秒轮询并只依赖原生通知会让未恢复会话、远端快照和没有事件来源的 Codex 版本永远不更新，故保留定时兜底。

只缩短轮询间隔能降低延迟但会放大 SQLite/远端读取压力，且不能建立 thread 过滤边界，故不采用。

## Consequences

显式恢复的本机 Windows Codex 会话在经过 owner、generation 和 thread 过滤的原生只读失效后可以更快刷新 `/events` 快照；没有通知时行为与之前相同，仍最多四秒刷新一次。事件流仍不是 timeline delta 或断线 replay，远端 SSH/WSL 流仍使用自己的有界轮询。新增的订阅句柄随流生命周期释放，慢消费者不会积压原生 payload。

验证使用 Rust updates 单测和 workspace 编译/Clippy；测试不连接真实 Codex daemon、不发送真实消息，真实 Windows 事件延迟仍需实机记录。
