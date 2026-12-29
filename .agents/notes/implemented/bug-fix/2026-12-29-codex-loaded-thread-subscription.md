# Agent Note: 已加载的 Codex 会话也需要订阅当前连接

Status: implemented

## Problem

Windows 通过 Tauri 主窗口命令新建 CLI 会话后，另一个连接能在原生服务中看到加载状态。该连接可以发送、停止并继续任务，原生协作模式却没有回到控制台。审批和目标变化也依赖当前连接收到的通知。只读预检只能证明线程存在。

## Decision

本机 CLI 和 IDE 在用户显式恢复后，由新连接调用一次带 `threadId` 和 `excludeTurns:true` 的 `thread/resume`，取得原生模式并订阅这个连接。复用已验证的现有连接时直接返回。写前保留未知回执，加载状态不能覆盖这条回执。被动查询和短命远端助手只读取加载状态。

恢复回执同时核对顶层目录和会话目录。当前版本的 `collaborationMode` 包含模式和模型设置，缺少模式表示旧服务无法确认本次生效设置。收到旧形状、未知模式或意外历史时保持未确认，输入建议也不能把缺失值当作默认模式。

本决定取代[原恢复策略](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)中仅凭已加载状态接管的分支。[事件失效](../architecture/2026-12-16-rust-codex-live-invalidation.md)继续约束事件归属和过滤。[WSL 发送](../feature/2026-12-22-rust-tauri-wsl-codex-send.md)、[被动观察](../architecture/2026-12-16-rust-codex-passive-observation.md)与[原 App 接入](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)有各自的权限范围。

## Alternatives considered

根据已加载状态省去原生调用能减少往返，却让当前连接错过设置和审批。根据上次发送意图填充计划模式实现简单，但读不到其他客户端的变更，也无法确认实际采用的模式。

## Testing

Windows x64 的 `isolated_task_continuation` 用 0.180.0 隔离守护进程和回环模型验证已加载会话接入、计划模式发送、中断、继续并回读。Debian 的 `bridge-cli` 在隔离服务重启后验证冷恢复、CSRF 和并发请求。两个客户端都只向模型发出一次继续请求。Rust 回归覆盖目录、模式、异常历史和重开后的未知回执。远端助手只走 `attach_loaded`。

## Consequences

新连接能取得原生模式和后续通知，代价是已加载的会话多一次原生往返。写入后断线可能让恢复状态长期未知。此时保存回执，阻止重复恢复。
