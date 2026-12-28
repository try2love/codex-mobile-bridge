# Agent Note: Windows Rust 真实 Codex catalog 认证边界

Status: implemented

本篇记录当时 Windows 同进程 Gateway 预览中的匿名认证边界；安装路径、listener PID 和 API 状态均为历史事实。当前 Tauri 桌面不运行 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

当时计划在 Windows Rust Gateway 预览上验证真实 Codex owner、CC Switch/Magpie
的只读 identity/model catalog 链路。该验证必须保留登录、CSRF、owner proof 和
不触碰真实会话的边界，不能通过读取或猜测本地 Gateway 密码来绕过认证。

## Decision

启动当时安装的 Tauri Rust EXE，并从概览页显式启动同进程 Gateway。只做匿名 HTTP
探针和进程/监听归属检查；不设置新密码、不读取 `profile.json` hash、不提交登录表单、
不调用 Codex RPC、不恢复/发送/审批/停止会话。后续真实 identity/catalog 验收必须
由用户在本机完成登录，或明确提供一次性测试凭据后再执行认证后的只读请求。

## Alternatives considered

从资料目录提取密码 hash、尝试默认密码或通过 Tauri 命令写入测试密码都可能改变
认证状态或暴露凭据，拒绝。直接连接 Codex `app-server-control.sock` 绕过 Gateway
也会失去 HTTP 登录、CSRF 和来源边界，拒绝。

## Consequences

本轮确认桌面生命周期和匿名入口可用，但无法把真实 Codex/Magpie catalog 结果扩大
为已验收：`GET /api/auth` 返回 200 anonymous；认证保护的 `/api/accounts`、
`/api/sessions` 和 `/api/sessions/diagnostics` 均返回 401。当前 Codex home 可见
原生 `app-server-control.sock`，但没有经过 Rust Gateway owner proof 的 catalog
响应证据。该阻塞是凭据/认证边界，不是 Rust fallback 许可。

## Testing

- 已安装 `Codex Mobile Bridge.exe` PID `45904` 启动成功。
- 显式启动 Gateway 后，`127.0.0.1:8787` listener owner PID 为 `45904`。
- `GET /api/auth`：HTTP 200，`authStatus=anonymous`、`authenticated=false`。
- `/api/accounts`、`/api/sessions`、`/api/sessions/diagnostics`：HTTP 401。
- 未读取账号、绑定、密码、token、模型响应或会话正文；未修改 Codex/Magpie/CC Switch。
