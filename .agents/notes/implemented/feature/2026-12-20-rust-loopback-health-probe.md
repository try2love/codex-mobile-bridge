# Agent Note: Rust 本机健康探针兼容

Status: implemented

## Problem

旧桌面/网络发现会在登录前通过 `GET /api/health` 判断本机网关是否存活。Rust
Gateway 只提供 `/api/auth`，导致旧健康探针无法区分“网关未启动”和“登录未完成”，
也没有保持原有本机来源限制。

## Decision

新增 Rust `GET /api/health` 只读端点，返回服务标识、当前 Gateway instanceId 和
通知能力。该端点在认证守卫中作为公开例外，但 handler 仍要求真实 peer 为 loopback、
Host 精确匹配当前 `127.0.0.1:<port>` 入口、没有 `Origin`，且拒绝 cross-site fetch。
LAN 入口、代理转发和浏览器跨源请求不会得到健康响应。端点不读取凭据、不创建会话、
不启动 Codex，不替代 `/api/auth` 登录状态。

## Alternatives considered

让健康探针复用 `/api/auth` 会把运行状态和认证状态耦合，且无法保持旧调用方的服务
标识；把端点暴露给所有监听入口会新增远程侦察面。采用严格 loopback/Host 检查，
保留兼容性而不扩大权限。

## Consequences

该端点仅供 Linux `bridge-cli` Gateway 的 loopback 状态探测；当前 Tauri 桌面不运行
Gateway，也不使用此 HTTP 探针。非本机来源仍需经过正常登录、CSRF 和 IP 规则。该端点
只是状态兼容切片，不代表 Python Gateway 的其他网络/云能力已迁移。桌面宿主边界见
[当前 Tauri 命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Testing

- Gateway API 合成测试确认未登录的 loopback `/api/health` 返回 HTTP 200、服务标识、
  instanceId 和 `notifications:false`。
- `cargo test --offline --locked -p bridge-gateway`：101 项通过。
- `cargo fmt --all -- --check`、Rust 依赖/运行时边界检查通过（Git 切片格式修复后
  将再次执行全局格式检查）。
