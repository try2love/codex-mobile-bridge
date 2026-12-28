# Agent Note: Tauri 本机 Codex 显式重命名

Status: implemented

## 问题

Tauri 概览已经能发现本机 Codex 会话，并在用户显式恢复后提供 live 操作，但没有安全的重命名入口。标题改写属于原生会话元数据写入，不能由只读列表自动触发，也不能在 owner、线程状态或写结果不确定时盲目重放。

## 决定

- 新增严格 `codexSessionRename({thread,id,title})` action。DTO 拒绝未知字段；thread 和 request UUID 必须非空；标题 trim 后必须为 1–120 个 Unicode 字符且不含控制字符。
- 仅操作当前 Tauri 进程中已经由用户明确恢复的 live session，不隐式 resume 或建立其他连接。业务提交经 `bridge_app::submit` 与 `Journal`，回执绑定完整 Codex owner、generation 和标题意图。
- `LiveCodexThread` 在写入前串行化操作，并核验 expected owner、连接 generation、Codex 原生 runtime owner、`thread/read` thread identity/provider/cwd 及 idle 状态；进入写入前再次核验 owner/runtime/idle。
- 精确调用原生 `thread/name/set`，成功响应后必须再次 `thread/read`，复核同一 thread identity、目标标题和 idle 状态。无法确认时返回 unknown；`UnknownResult` 不会自动重试，Journal 对相同请求 ID 保留 unknown 并拒绝重复派发。
- 概览只提供用户主动点击后的标题输入/确认；unknown 明确显示不会自动重试。桌面仍不启动/管理 Bridge Gateway、不创建 Bridge 命名管道或 Unix socket，关闭桌面即退出该 owner 进程；Codex 自己的 app-server socket 仅用于核验/调用其原生 owner。
- 运行时继续遵循[桌面本机命令宿主边界](../architecture/2026-12-20-rust-desktop-command-host.md)和[本机 Codex live 控制](2026-12-20-rust-tauri-codex-live-control.md)。这与[新会话创建时的初始标题物化](../architecture/2026-12-17-rust-codex-independent-app-creation.md)不同：本操作只改动已存在且已明确恢复的线程。

## 备选方案

- 从只读会话索引自动推导或覆盖标题：拒绝，列表读取不能隐式改变用户会话。
- 未连接时自动恢复，或通过桌面 Gateway/Bridge 本机 IPC 转发：拒绝，违反显式 live owner 与桌面无 Gateway/无 Bridge IPC 的边界。
- 对超时的 `thread/name/set` 使用相同 request ID 再写一次：拒绝，原生方法没有幂等请求 ID，超时无法证明第一次没有生效；用只读回执和用户自行发起的新操作处理。

## 后果

重命名只对 Windows Tauri 中已显式恢复、owner 和线程状态均通过核验的本机会话开放；历史归档或只读列表不能重命名。用户关闭并重开桌面后需重新显式恢复。Codex 如果接受标题写入但 `thread/read` 无法确认，UI 保留 unknown 结果，不代表标题已成功或失败，也不会自行重复写入。Windows 真实 app-server owner/provider 的现场兼容还需单独验证。

## 测试

- Rust application 测试覆盖标题边界、提交规范化、unknown 回执不重复派发。
- Rust Codex 测试覆盖 `thread/name/set` 请求参数、`thread/read` 标题/identity/idle 确认及 unknown 不重试。
- Rust storage 测试覆盖相同请求 ID 的 unknown 隔离和标题意图绑定；Rust desktop 测试覆盖严格 DTO、标题拒绝与未恢复会话拒绝。
- UI 定向测试覆盖显式重命名控件、无自动重试、Tauri adapter 和同步资源。

## 边界

fake app-server 与单元测试不替代真实 Windows Codex owner/session 验收；本切片不触碰真实会话，不改变 Gateway、Linux CLI 服务模式、Python 迁移状态或远端 SSH/WSL 能力。
