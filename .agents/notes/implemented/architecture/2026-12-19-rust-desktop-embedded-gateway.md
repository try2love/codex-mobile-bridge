# Agent Note: 桌面 Tauri 同进程托管 Rust Gateway

Status: implemented

[桌面重新承载网关与原生会话](../../proposed/architecture/2027-01-01-rust-desktop-gateway.md)承接本轮同进程网关、跨平台 Hosted 初始化和 Windows 交付。下文保留本篇独立理由与原验收范围；当前扩展能力和现场验收缺口见该记录。

> 历史实现：本篇桌面同进程 Gateway 已被[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代；当前 Tauri 不运行 Gateway、不提供 HTTP listener。下文桌面行为与验证只代表历史版本，Linux CLI 服务生命周期仍有效。

## Problem

桌面独立 `bridge-gatewayd` 通过 Windows 命名管道或 Unix socket 接受 Tauri 管理。桌面和网关分离后，用户退出控制台时服务仍运行；worker、实例接管、跨进程授权和打包清单增加了不必要的生命周期与安全面。用户要求桌面程序退出时整体退出，只有 Linux CLI 保留独立服务方式。“移除 Gateway”在本决定中指移除桌面独立 Gateway 进程，不移除手机和 Web 工作台所需的 HTTP Gateway 能力。

## Decision

Windows、macOS 和 Linux Tauri 桌面在自身进程内持有 `RunningGateway`，通过 Rust API 直接执行网关状态、启停、配对、设备、客户端库存、Codex 身份及客户端入口管理。桌面版不再构建或启动 `bridge-gatewayd`，不使用本机命名管道或 Unix socket 连接 Gateway，也不新建本机管理 HTTP 面。`bridge-gateway` 库及其 HTTP/Web 服务仍在桌面程序运行期间提供手机和工作台所需接口；桌面退出时停止该同进程服务并释放 listener。

用户通过托盘退出、系统退出请求、正式应用退出或关闭主窗口时，Tauri 先阻止退出，等待 Gateway 停止并释放 HTTP listener，再结束进程。自动启动仍只控制 Tauri 启动时是否启动同进程 Gateway。Linux `bridge-cli` 的 Ratatui 交互入口、退出终端后服务继续运行及仅交互内显式停止保持独立；窗口关闭与 Linux CLI 控制通道的当前规则见[桌面退出与无套接字 CLI 服务控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)。

桌面命令继续拒绝非主窗口调用，所有 Gateway 操作验证当前运行实例，避免旧 UI 事件操纵新实例。远端 helper factory 与打包资源继续由 Gateway 使用；移除桌面 Gateway sidecar 时不得丢失 SSH/WSL 适配器加载。桌面不是脱离 UI 生命周期的后台 Gateway 服务；只有 Linux `bridge-cli` 可在交互界面退出后保留服务实例。

## Supersession

桌面独立 Gateway 与其 named pipe/Unix socket 管理协议现由本篇取代；Linux CLI 的独立服务决定继续有效，但其管理控制不再使用 Unix socket。同步审计[桌面 Gateway IPC 历史快照](../../archived/architecture/2026-12-16-rust-gateway-control.md)、[同进程桌面与 CLI 宿主](2026-12-16-rust-single-process-hosts.md)、[桌面独立 Gateway 历史快照](../../archived/architecture/2026-12-18-rust-independent-desktop-gateway.md)与[完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

2026-12-20 起，本篇关于桌面保留 HTTP Gateway 的决定由[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代：Tauri 不链接或启动 Gateway、不绑定 HTTP，也不使用 Bridge 自有 IPC；只有 Linux `bridge-cli` 提供脱离交互界面的服务。下文的桌面 Gateway 包、运行与 listener 验证仅记录当时版本，不代表当前桌面行为；Linux CLI 服务生命周期仍有效。

## Alternatives considered

独立 worker 可以让手机服务在控制台完全退出后继续，并允许重开窗口接管；但这与用户要求的桌面生命周期相反，也需要跨进程端点、实例发现和升级协调。删除全部 HTTP Gateway 则会同时移除现有手机及 Web 工作台接口，不属于本决定。通过 loopback 管理 HTTP 可以替代命名管道和 Unix socket，却保留额外管理面且没有必要，因为 Tauri 与 Gateway 同进程。Linux CLI 保持当前独立服务是已明确要求的例外；其无 socket 锁文件和 pidfd 停止路径见[桌面退出与无套接字 CLI 服务控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)。

## Verification

- `cargo fmt --all` 通过。
- `cargo test --offline -p bridge-desktop`：13 项通过；测试确认退出请求协调器只启动一次 shutdown、shutdown 完成前不放行，Gateway listener PID 等于 Tauri 进程、旧 instance 停止请求被拒绝，应用 shutdown 后 listener 释放。
- `node scripts/check-rust-boundaries.cjs`：10 个 workspace crate 的依赖边界通过，desktop 直接依赖 `bridge-gateway`，无 `bridge-control` crate。
- Windows `scripts/package-rust-windows.ps1` 完成 x64 release 打包；`scripts/test-rust-windows-preview-install.ps1` 的隔离安装、崩溃恢复、幂等与回滚测试通过。原位安装事务 `.local/windows-preview/20261219-105436-947/record.json` 6/6 payload 摘要匹配且无 `bridge-gatewayd.exe`。安装后 Tauri PID `10264` 与 `127.0.0.1:8787` listener PID 相同，匿名 `/api/auth` 返回 HTTP 200。
- Windows x64 新安装事务 `.local/windows-preview/20261219-125736-283/record.json` 已实测主窗口 X 关闭后应用退出且 `127.0.0.1:8787` listener 释放。托盘菜单退出尚未单独实机触发；Linux GUI smoke 已更新但本机缺少 Xvfb/Openbox/`wmctrl`/`xdotool`，未运行。macOS 原生 GUI、Linux CLI 脱离终端现场运行及 CC Switch/Magpie app-server 实机目录仍未验收。
- Linux CLI 脱离终端服务生命周期已在 Linux ext4 与 PTY 中验证；Linux GUI smoke 因缺少 Xvfb/Openbox/`wmctrl`/`xdotool` 未运行，macOS 与 Linux 原生桌面 GUI 验收仍待完成。Windows 新包已安装，主窗口关闭退出已实测；托盘菜单退出尚未单独实机触发。

## Consequences

主窗口关闭与正式退出都停止 `bridge-gateway` 提供的桌面 HTTP 服务；托盘图标只提供显式退出与窗口显示，不承担后台驻留。移除桌面 worker、实例发现端点、named pipe/Unix socket 与 sidecar manifest 后，跨进程身份传输和升级协调面随之消失；Tauri 主窗口命令仍负责本机管理权限，公开 HTTP 路由不获得配对、设备或身份快照权限。强制结束时系统关闭同进程 listener，不会遗留独立 Gateway worker。更新至新版本前，旧版 sidecar 如仍运行仍需按安装事务核验并退出，避免端口冲突或旧资料并发写入。Linux CLI 的独立服务保留；其服务管理现在使用锁文件和 pidfd，而非本机 IPC socket。

[历史快照：Tauri 桌面与 Rust 网关分离进程](../../archived/architecture/2026-12-18-rust-independent-desktop-gateway.md)

[历史快照：独立 Rust 网关的本机管理通道](../../archived/architecture/2026-12-16-rust-gateway-control.md)
