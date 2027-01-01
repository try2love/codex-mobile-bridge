# Agent Note: Tauri 本机 Codex live 会话控制

Status: implemented

## Problem

Tauri 桌面已经可以只读读取 Codex 身份、会话索引、历史和运行状态，但没有本机写入口。若继续让桌面通过旧 HTTP Gateway 发送、恢复或停止，会重新引入被用户移除的桌面 Gateway 生命周期、本机管理 IPC 和 Python fallback；若每次调用都自动恢复线程，又会把只读打开变成不可见的写操作。

## Decision

`bridge-desktop` 的 `Console` 直接持有按 thread 归属的短生命周期 `LiveCodexThread` 注册表、恢复串行锁和共享 `Journal` 回执。它提供三个显式 Tauri action：

- `codexSessionResume` 只接受 `{thread, activate:true}`。命令发现已选 Profile 的 `LocalRuntime`，通过 `PendingCodexThread::prepare` 重新核验 thread provenance、Codex 原生进程身份、数据目录和连接 generation；只有用户明确激活才会调用 `thread/resume`。恢复尝试先写入 `Journal::resume_attempts`，`NotSent` 才清除未知回执，`Unknown` 保留未知状态并拒绝自动重试；成功后启动只读事件观察并把连接放入当前 Tauri 进程注册表。
- `codexSessionSend` 只接受 thread、非空 request UUID、文本和最多 8 个 Skill；它不会自动恢复未连接会话，调用 `LiveSession::owner` 后用 `bridge_app::submit` 绑定 owner 和 `Journal`，结果只返回 `accepted`、`rejected` 或 `unknown`。本切片不接收浏览器自选的文件引用或附件；它们需要独立的本机路径/摘要校验切片。
- `codexSessionStop` 只接受 thread、request UUID 和受限 turn ID，同样要求已有 live 连接并通过 `submit` 写回执，精确调用原生 `turn/interrupt`，不根据历史或缓存猜测活动任务。

桌面注册表只存在于 Tauri 进程中；窗口关闭时连接和代理随进程一起释放，不启动 `bridge-gateway`，不绑定 HTTP，不建立 Bridge 命名管道或 Unix socket。Linux `bridge-cli` 的服务生命周期和 Gateway API 不变，仍是唯一服务入口。适配器只把这三个 action 加入 Tauri invoke allowlist，未迁移的旧网页 HTTP 路由不会被偷偷重连。审批读取与 native 回应随后沿用同一 live 注册表，见[本机 Codex 审批读取与回应](2026-12-20-rust-tauri-codex-approvals.md)。

## Alternatives considered

把三个命令转发到桌面 Gateway 可以少写适配代码，但会违反桌面退出即整体退出及无 Gateway 约束，不采用。为每次发送临时建立连接并自动 `thread/resume` 能避免进程内状态，却无法安全处理未知恢复结果，也会让发送隐式唤醒 Codex，不采用。复用历史观察结果作为写入 owner 会把短命 proxy generation 当成安全凭据，不采用；每次写操作都重新调用 `LiveSession::owner` 并由回执绑定真实 owner。

## Consequences

Windows x64（以及已具备 owner 校验的平台）桌面现在有明确的本机恢复、文本发送和停止后端契约，重复 request UUID 不会重复提交，网络/进程身份变化会 fail closed。桌面进程退出会丢弃 live 连接，重新打开必须再次显式恢复；这正是没有后台 Gateway 或管理 IPC 的代价。附件、项目引用、审批回应、异步问题和 UI 工作台仍需后续切片，不能把当前三个 action 宣称为完整 Web 工作台迁移。

## Testing

Rust Desktop 单测覆盖恢复必须带 `activate:true`、Tauri DTO 拒绝未知字段、发送/停止在未显式恢复时拒绝隐式连接，以及构造时创建本地 `receipts.sqlite`。`cargo check -p bridge-desktop --offline` 和 `cargo fmt --all` 已通过；真实 Codex app-server socket、进程 owner、消息正文和未知网络结果仍需在 Windows 原生验收中单独记录，合成测试不能替代现场验收。
