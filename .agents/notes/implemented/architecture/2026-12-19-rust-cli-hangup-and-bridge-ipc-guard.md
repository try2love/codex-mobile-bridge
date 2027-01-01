# Agent Note: Linux CLI 挂断退出与 Bridge IPC 架构护栏

Status: implemented

## Problem

Linux 终端关闭通常向 Ratatui 前台进程发送 `SIGHUP`。如果 CLI 只等待
`Ctrl+C`，终端关闭后的清理路径不确定，可能留下未恢复的终端状态。桌面与 Linux CLI
的生命周期也容易被重新混为一谈，让桌面再度启动 Gateway，或添加 Bridge 自己的
命名管道、Unix 管理套接字或 `bridge-gatewayd` sidecar。

## Decision

`bridge-cli` 在 Linux 交互控制台同时等待 `Ctrl+C` 和 `SIGHUP`；两者都只恢复
Ratatui 并退出前台控制台，不触碰脱离终端的服务 worker。服务停止仍只能通过
交互界面的 `S` 后 `Y` 调用 `pidfd`，服务身份继续由私有 `flock` 锁、状态 JSON、
UID、可执行文件设备/inode 和 `/proc` 启动代次核验。

桌面 `bridge-desktop` 不链接或运行 `bridge-gateway`，不监听 HTTP，不创建 Bridge
管理命名管道或 Unix socket；关闭窗口与选择退出都会结束整个 Tauri 进程。Codex 原生的
`app-server-control.sock` 是外部协议端点，不属于 Bridge 管理 IPC，保持现有
owner 核验和连接规则。只有 Linux `bridge-cli` 可以离开交互界面继续运行服务。

`scripts/check-rust-boundaries.cjs` 扫描 Desktop 与 CLI host，并检查 Desktop 可达的平台
实现，禁止新增 `bridge-gatewayd`、HTTP listener 或 Bridge 管理命名管道/Unix socket。
唯一例外是 `bridge-platform` 中只连接、从不监听的 Codex 原生 app-server socket 客户端；
检查要求该连接继续绑定 `app-server-control.sock`，不把它当成 Bridge 管理 IPC。

## Alternatives considered

只等待 `Ctrl+C` 无法覆盖关闭终端时的 SIGHUP；让 SIGHUP 停止后台服务则违背
“只有交互内才能终止网关”。保留 Bridge 自有管理 socket 可以复用旧生命周期协议，
但会重新引入跨进程身份和权限面；桌面命令直接由 Tauri 管理，Linux CLI 则用锁文件和
pidfd 控制服务，因此不需要该通道。

## Verification

- Linux 的挂断验收向伪终端内的 `bridge-cli` 发送 `SIGHUP`。`script` 是父进程，各版 util-linux 对转发信号的处理有差异。测试记录 shell 在 `exec` 前的 PID，打开 pidfd 并核对 `/proc/<pid>/exe` 指向本次测试程序，再用该句柄发信号。Debian x64 上五项交互测试通过，包括原网关实例继续监听、第二个控制台接管与确认停服。

- `rustfmt --edition 2024 --check rust/cli/src/console.rs` 通过。
- 定向 `cargo test --offline --locked -p bridge-cli -p bridge-desktop` 通过；CLI
  PTY 覆盖 `Q`、`Ctrl+C`、`SIGHUP`/终端挂断、第二控制台接管和 `S`+`Y` 停止，桌面
  测试覆盖 cli-only 状态、拒绝启停和不启动 listener。
- `node scripts/check-rust-boundaries.cjs` 通过，当前 11 个 workspace package
  的依赖方向、无 Python 回流和无 Bridge 管理 IPC 护栏均通过。
- Debian WSL x64 上的 `scripts/smoke-rust-web.cjs` 通过真实 CLI 和合成 Codex 资料验证 Chromium、WebKit 的 1280 像素 WebSocket 与 390 像素 SSE 登录及历史更新。测试设置 120×40 的伪终端并去掉控制序列再匹配提示，避免终端标题已出现而服务尚未就绪。离开和接管后分别核对 PID、实例 ID 和回环健康响应。成功停止后清理跳过重开控制台，因为有配置的控制台会自行启动服务。

## Consequences

终端挂断不会留下异常的 Ratatui 状态，也不会停止 Linux CLI 后台服务。桌面窗口
或托盘退出仍是整个 Tauri 应用的退出；希望离开终端后继续提供 HTTP 的用户只能
使用 Linux `bridge-cli`。旧 Python/Electron IPC 文档仅保留为迁移历史，不能作为
Rust/Tauri 运行时依赖。

## Supersession

本篇的桌面 `RunningGateway` 与 HTTP listener 描述记录的是当时的实现，现由[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代：桌面不再链接或运行 Gateway。Linux CLI 关于 `Ctrl+C`、`SIGHUP`、`flock`、状态记录和 pidfd 的服务控制约束继续有效。
