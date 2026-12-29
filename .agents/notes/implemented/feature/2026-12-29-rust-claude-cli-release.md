# Agent Note: 从原版连接管理释放本机 Claude Code

Status: implemented

## Problem

用户在原版工作台继续 Claude Code 后，命令行会话由该登录独占。关闭页面仍然占用执行进程。现有宿主的通用清理会在超时后终止子进程，超出了普通释放所授予的权限。共享面板目前只能找到 Codex 订阅。

## Decision

只列举当前宿主已持有的本机执行者。网关沿用回环管理、显式控制开关和登录归属，桌面沿用本机命令及账号写锁。每代连接有独立标识。面板提交精确选择，回执与配置、客户端、登录及连接代次绑定。读取和核对都不能启动 CLI。

等待期间释放写锁。用户选择停止时，原执行者核验本轮任务、权限和进程后发送一次原生中断。关闭输入前再次核验当前登记和空闲状态。只有原子进程实际退出且原会话登记解除才能确认释放。超时保留未确认回执，核对仅观察，避免再次中断或影响新连接。

### 当场审计

[逐条释放](../../implemented/feature/2026-11-01-cli-connection-release.md)和[有界核对](../../implemented/bug-fix/2026-11-30-cli-selected-release-and-bounded-checks.md)规定原面板语义。[本机桌面](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)与[网关](../../implemented/feature/2026-12-28-rust-linux-claude-session-control.md)各自维护控制归属。[Mac 强制退出](../../implemented/feature/2026-11-11-mac-claude-owned-cli-release.md)、[远端助手](../../implemented/feature/2026-12-28-tauri-claude-remote-control.md)和 [Claude Desktop](../../implemented/feature/2026-12-29-windows-claude-desktop-control.md)有独立授权。

## Alternatives considered

复用宿主停机逻辑可减少生命周期分支，但慢退出可能触发强制终止。仅按会话 UUID 查找当前进程能复用历史入口，却可能让迟到的操作命中新登录恢复的另一代进程。用 Codex 退订流程能复用现有面板回执，Claude Code 的独占标准输入则需要原子进程退出证据。

## Testing

Windows x64 上的 `isolated_claude_release` 与 Debian x64 的独立 CLI 网关使用隔离的 Claude Code 2.1.358 和回环模型服务。任务启动后旧标识失效，等待可以升级为停止，正常退出后进程登记清空。重连分配新标识，重复提交返回原回执。另一登录看不到连接和操作记录，提交同一请求也被拒绝。Chromium 和 WebKit 的原版会话菜单分别在 1280 与 390 像素视口执行释放。

## Consequences

原版面板可同时管理 [Codex 订阅](2026-12-29-rust-codex-cli-release.md)和 Claude Code 进程，按客户端分别提交。关闭标准输入后，进程可能仍在写历史和清理登记。释放操作等候真实退出，超时或出现新登记时保留未确认结果，后续核对仅观察原执行者。

