# Agent Note: Windows Codex AF_UNIX owner 夹具

Status: implemented

## Problem

Windows x64 的 Codex owner 预检已经通过 Winsock AF_UNIX 连接现有 control socket，并用 `SIO_AF_UNIX_GETPEERPID` 核验 peer PID。此前只有路径规范化单测和真实机器上的失败记录，缺少不触碰 Codex 进程的隔离夹具，无法区分连接端点、peer 身份和“没有 listener”三类结果。

## Decision

`bridge-platform` 的 Windows x64 单测在测试模块内用 Winsock 创建临时 AF_UNIX listener，使用当前测试进程作为受控 peer，调用生产 `inspect_codex_socket_owner` 完整走父目录、连接、peer PID、进程代次、映像和用户 SID 核验。测试只持有自己创建的 socket，结束时关闭句柄并删除路径，不查找、停止或重启外部 Codex。

另一个隔离测试对不存在 listener 的短路径调用同一 owner 预检，明确保留 Winsock `10061` 的 `io::ErrorKind::Other` 连接失败分类，并确认错误文本包含 connection failure。该结果不伪装成 owner mismatch、权限拒绝或“已停止”的证明；生产重试和连接语义不变。

这组夹具与[Windows 无 Gateway 预览原位验收](../process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)中的真实 `10061` 记录互补，也延续[Codex 被动观察](../architecture/2026-12-16-rust-codex-passive-observation.md)要求的 peer PID/进程代次核验边界。

## Alternatives considered

- 只断言 `connect_existing` 的失败字符串：实现简单，但不能覆盖实际 listener、`SIO_AF_UNIX_GETPEERPID` 或后续 owner identity 检查，因此无法防止 peer PID 校验退化。
- 启动真实 Codex daemon 再连接：能提供真实映像，但会读取或改变用户会话并把安装、账号和 daemon 状态混入单测，违反隔离和不重启真实 Codex 的约束。
- 把 `10061` 映射成新的 `PermissionDenied`/“无 owner”错误：表面上更容易给 UI 分类，但会改变既有连接语义，也掩盖端点拒绝与身份不匹配的区别，因此不采用。

## Testing

Windows x64 上运行：

- `cargo fmt -p bridge-platform`
- `cargo test --locked -p bridge-platform socket_owner_tests -- --nocapture --test-threads=1`（2 passed）
- `cargo test --locked -p bridge-platform codex_runtime -- --test-threads=1`（8 passed）

Linux/macOS 不编译 Windows raw Winsock 夹具；真实 CC Switch/Magpie owner 兼容仍需独立的 Windows 现场验收。

## Consequences

现有 AF_UNIX endpoint 的连接和 peer PID 证明拥有可重复的 Windows 隔离回归，listener 缺失时的 `10061` 也不会被误报为另一个安全状态。代价是夹具依赖 Windows x64 Winsock，不能替代真实 Codex 映像、profile 或 CC Switch/Magpie 端到端验收；socket 父目录必须使用短、canonical 的本地路径以满足 Windows 108 字节 AF_UNIX 限制。
