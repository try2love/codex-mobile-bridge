# Agent Note: 桌面关闭即退出与 Linux CLI 无套接字服务控制

Status: implemented

> 历史边界：本篇的桌面 HTTP Gateway 已被[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代；桌面现在无 Bridge Gateway、HTTP listener 或管理 IPC。本文仅保留 Linux CLI 的服务退出、接管和无套接字控制契约；下文桌面 Gateway 仅是历史记录。

## Problem

> 历史桌面背景：本节描述的是当时仍由 Tauri 进程提供 HTTP Gateway 的状态；该桌面方案已由 [Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md) 取代。Linux `bridge-cli` 服务边界在后文单独保留。

桌面 HTTP Gateway 已并入 Tauri 进程，但主窗口关闭仍会隐藏或最小化，导致用户误以为程序已退出、HTTP listener 却继续运行。Linux CLI 是唯一允许离开交互界面后继续运行的独立服务入口，其后台控制仍使用本机 Unix 域套接字，与不使用本机命名管道或 Unix 套接字的要求冲突。“移除 Gateway”指桌面不再保留独立后台 Gateway 进程；桌面运行期间仍由 Tauri 进程提供兼容手机和 Web 工作台的 HTTP 能力。

## Decision

> 当前态说明：本节中关于 Tauri/桌面内嵌 Gateway、HTTP listener、退出协调器及其生命周期的内容只记录当时方案，已由 [Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md) 取代。当前桌面不运行 Bridge Gateway、不绑定 HTTP、不创建 Bridge 管理 IPC；退出窗口会结束整个 Tauri 程序。本节 Linux `bridge-cli` 的服务生命周期契约仍有效。

Windows、macOS、Linux Tauri 主窗口收到关闭请求时调用应用退出；现有退出协调器阻止提前退出，等待同进程 `RunningGateway` 停止并释放 HTTP listener 后再结束桌面进程。托盘“退出应用”使用相同路径。桌面不运行独立 Gateway daemon，但在自身进程和应用生命周期内提供 HTTP/Web 服务；不为 Tauri 管理建立本机 IPC。只有 Linux `bridge-cli` 可在交互界面退出后保留独立服务实例。

Linux `bridge-cli` 仍是唯一脱离交互控制台后继续运行网关的服务入口。CLI 通过资料目录内固定且不删除的 `cli-service.lock` 使用 `flock` 唯一化服务，以原子替换的 `cli-service.json` 报告实例和进程身份；退出清理状态文件但保留锁文件。身份包含有效 UID、可执行文件设备/ inode 和 `/proc/<pid>/stat` 启动时间。只有记录、活动锁与当前程序身份一致时，交互界面才可控制实例；停止操作通过 `pidfd_open` 二次核验后发送 `SIGTERM`，服务调用 `RunningGateway::stop` 并等待 listener 关闭。Linux 内核不支持 pidfd 或身份无法确认时，停止失败关闭，不退化成可能命中复用 PID 的普通信号。

Ctrl+C、Q 或终端关闭只结束 CLI 交互进程；只有 CLI 中 S 后 Y 才请求停止服务。重复启动接管活动实例；后台服务仅监听本机 HTTP 与 profile 明确允许的局域网 HTTP，不新增管理端口或 socket。

## Supersession

本篇将[同进程桌面与 CLI 宿主决定](2026-12-16-rust-single-process-hosts.md)中的“关闭窗口隐藏”和“CLI Unix socket 控制”更新为当时的规则。2026-12-20 起，本篇的桌面 HTTP/Gateway 语义由[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代：当前 Tauri 不运行 Gateway、不绑定 HTTP，也不使用 Bridge 自有 IPC。Linux CLI 的文件锁、状态记录、pidfd、Ctrl+C/Q/S+Y 生命周期规则仍有效，并继续符合[完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)中的 CLI 形态；本篇记录的桌面 listener 测试仅代表当时版本。

## Alternatives considered

> 以下取舍按当时桌面内嵌 Gateway 的背景记录；当前桌面架构由 [Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md) 约束，不应从这些旧桌面方案推断当前能力。

窗口关闭继续隐藏可保留托盘驻留和手机访问，但与用户要求的“退出程序就是整个退出”不符。删除桌面全部 HTTP Gateway 功能会破坏手机和 Web 工作台接入，本决定只移除独立后台进程。保留 Unix socket 可复用对端凭据并简化命令往返，但用户明确要求移除本机套接字；固定文件锁与 pidfd 信号保持 Linux CLI 后台服务功能而不暴露 IPC 端点。直接以 PID 发送信号的实现更简单，但在进程退出和 PID 复用之间存在误停其他进程的风险，因此只采用 pidfd，并在不支持时拒绝停止。

## Linux CLI 首次配置验证

交互测试经同一伪终端启动入口验证首次配置、离开、接管和确认停服。首次配置对密码派生和原子写入单独给出 30 秒上限，重新读取端口、目录和局域网开关后再开始等待服务。把两段共用十秒会在并行编译时将初始化耗时误报为网关超时。终端按完整字节流识别跨读取边界的中文标签。停止确认前检查监听可达，确认后检查端口释放和资料锁可重新获取。

## Historical verification

> 本节中有关桌面 Gateway/listener 的安装与退出结果仅是旧嵌入式 Gateway 版本的历史证据，不代表当前桌面状态；Linux CLI 生命周期验证仍作为 CLI 契约证据保留。

- WSL Debian ext4 `cargo test --offline --locked -p bridge-cli -p bridge-desktop` 通过：CLI 5 个单测、3 个 PTY 生命周期测试、桌面 13 个测试；PTY 实测 Ctrl+C/Q 后服务保持、第二 CLI 接管、S+Y 后 listener 关闭。
- WSL Debian ext4 `cargo test --offline --locked --workspace` 通过：278 项通过、2 项忽略；包含 CLI/桌面、Codex、Gateway、存储和远端 helper 测试。
- Windows x64 包由 `.local/windows-preview/20261219-125736-283/record.json` 事务安装，六个 payload 摘要和文件集通过。已安装 GUI 启动 Gateway 后点击主窗口 X，确认 Bridge 进程退出且 `127.0.0.1:8787` listener 释放；随后重新打开可见桌面供观察，Gateway 保持停止。
- `cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`、`npm run verify-notes`（520 篇）及 `bash -n scripts/smoke-rust-linux.sh` 通过。全 workspace Clippy 使用 `-D warnings -A dead_code` 通过；不加例外时被既有 `bridge-transport::target::Wsl` 未使用字段 warning 阻断。
- Linux GUI smoke 已改为验证窗口关闭退出，但当前 Debian 环境没有 Xvfb/Openbox/`wmctrl`/`xdotool`，未运行 GUI smoke。macOS 与 Linux GUI 原生验收仍待完成。

## Consequences

> 本节中桌面 Gateway 共用库和资料目录的描述是当时方案的历史后果，不代表当前 Tauri 拓扑；Linux CLI 锁、状态记录与 pidfd 的约束仍适用。

窗口 X 不再保留托盘后台实例；希望继续手机访问时必须显式使用 Linux `bridge-cli`。CLI 锁文件必须保持固定 inode，不能在服务停止时删除或重建，否则可能同时出现两个锁持有者。文件记录不是权限凭据；每次信号前都要重验真实进程身份。pidfd 不可用的平台或内核不会获得隐式的弱安全停止路径。桌面和 CLI 共享 Gateway 库、HTTP 协议及资料目录锁；两者不能同时管理同一资料目录。Linux 内核不提供 pidfd 时，CLI 仍可观察并保留服务，但不能用较弱的 PID signal 替代安全停止。
