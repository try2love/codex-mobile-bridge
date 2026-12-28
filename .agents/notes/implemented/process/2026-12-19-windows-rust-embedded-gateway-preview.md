# Agent Note: Windows 同进程 Gateway 预览安装

Status: implemented

本篇记录 2026-12-19 同进程 Gateway 预览包的历史安装、listener 和关窗 smoke。结果仅描述当时版本；当前 Tauri 桌面不运行 Gateway，唯一服务入口为 Linux `bridge-cli`，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

桌面 Gateway 从独立 `bridge-gatewayd.exe` 与本机 IPC 改为 Tauri 同进程托管后，需要真实 Windows x64 安装验证打包清单、安装事务、进程拓扑和 HTTP listener 归属。此前已安装预览使用旧 sidecar 架构，不能证明新程序不依赖命名管道或独立 Gateway。

## Decision

使用当前 `refactor/rust-tauri` 工作树构建 Windows x64 Tauri 预览，并由事务安装器原位替换 `%LOCALAPPDATA%\Programs\Codex Mobile Bridge`。较早同进程预览 ZIP SHA-256 为 `7d9a637d52eb1b9f4c431748aae8bf6cccaccee219f18f699fc575d2872232d9`，桌面 EXE SHA-256 为 `7dd465985eda913868fcaffd49ef29e3883699d051a4db102c64c9881bccbb14`；事务 `.local/windows-preview/20261219-105436-947/record.json` 已完成安装。

安装前，旧预览 Gateway PID `22720` 与桌面 PID `50384` 均按绝对镜像路径、进程名及创建时间核验；旧 Gateway 在 `8787` loopback listener 上运行，旧设备页显示无有效登录记录。按用户先前授权，仅结束安装目录中这两个 Bridge 进程，未停止 Codex、Magpie、CC Switch、SSH/WSL 目标或其他进程。安装备份及回滚资料由该事务记录管理。

按[桌面退出与无套接字 CLI 服务决定](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)构建的首个更新包 ZIP SHA-256 为 `70a3e4b76b49d70e14ba541d8d4ad551c4be19dc63bdcae94224bd5d7b9658ba`，桌面 EXE SHA-256 为 `109b86d158a3f130061d229bf549877e30498c81c60218c12a4dfbdf27ef3694`；安装事务 `.local/windows-preview/20261219-125736-283/record.json` 保留为历史记录。

新增 Tauri 只读账号列表后，Windows x64 重建包 ZIP SHA-256 为 `9458343233c25afcbd8c5d120e9004fcac730962f0c598b431babb04c7d1ea54`，桌面 EXE SHA-256 为 `65b45ffab796604c40f5afd998c75e0c038492d9a253d0955d0d651594d056ac`。事务 `.local/windows-preview/20261219-170822-774/record.json` 状态为 `installed`，六个 payload 摘要及文件集全部通过核对，旧安装留存在该事务的 `previous-installation` 回滚副本中。隔离安装器完整运行崩溃恢复、幂等和回滚测试后，实际替换了唯一已安装的 Bridge 桌面实例；关闭进程前确认其绝对路径属于 Bridge 安装目录，未发现 8787 listener，未停止 Codex、CC Switch、Magpie 或会话。安装目录现在只有 Tauri Rust 桌面进程，不含 Gateway sidecar 或 Python runtime。

最新安装启动时 profile 的 `autoStart` 为 `false`，UI 显示 Gateway 已停止。通过主窗口按钮启动后 UI 显示 Gateway 运行中和 `http://127.0.0.1:8787`。随后点击主窗口 X，Tauri 进程退出；Windows 进程清单确认安装 EXE 不再运行，`127.0.0.1:8787` 无 listener。再次启动后保留可见桌面窗口供用户观察，Gateway 维持停止，避免后台监听。

## Existing decisions reviewed

- [桌面同进程 Gateway](../architecture/2026-12-19-rust-desktop-embedded-gateway.md)：本次历史安装验证当时 Windows x64 进程拓扑和 sidecar 移除；当前桌面拓扑见[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)，且本次不是完整三平台验收。
- [Windows Rust 预览安装事务](2026-12-16-windows-rust-preview-installation.md)：保留备份、摘要核验、恢复与不触碰 Codex 会话的约束；新的事务目录独立于旧事务。
- [Linux CLI 宿主决定](../architecture/2026-12-16-rust-single-process-hosts.md)与[无套接字 CLI 服务控制](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)：Linux `bridge-cli` 的脱离终端服务继续保留，但后台控制改用文件锁与 pidfd。

## Alternatives considered

只运行 `cargo test` 或构建包可避免影响当前安装，但不能证明实际安装目录不再带有 sidecar，也不能确认正在提供 HTTP 的 PID 是 Tauri。使用独立预览目录保留旧安装更容易回滚，却不能直接替换用户指定的已安装版本；因此沿用已有事务安装器，保留完整前版本备份。

## Verification

- `scripts/package-rust-windows.ps1` 完成 Windows x64 release 构建和归档。
- `scripts/test-rust-windows-preview-install.ps1` 通过隔离安装、崩溃恢复、幂等和回滚测试。
- 最新安装事务 `.local/windows-preview/20261219-170822-774/record.json` 状态为 `installed`，六个 payload 摘要及完整文件集核验通过；安装目录没有 Gateway sidecar 或 Python 运行时目录。替换后已启动可见桌面，唯一安装进程保持运行，profile 的 autoStart 关闭且端口 8787 未监听。
- Windows GUI 实测启动同进程 Gateway 后点击主窗口 X，确认安装 EXE 进程退出且端口 `8787` listener 释放；随后重新启动桌面供用户观察，Gateway 未自动启动。
- Linux WSL ext4 `cargo test --offline --locked -p bridge-cli -p bridge-desktop` 通过 5 个 CLI 单测、3 个 PTY 生命周期测试和 13 个桌面测试；新增 Ctrl+C/Q 仅退出 CLI、第二次 CLI 接管并 S+Y 停止的验证。
- 本轮 Windows 原生 `cargo test --locked -p bridge-desktop` 与 WSL Debian ext4 同命令各通过 16 项；`cargo clippy -p bridge-desktop -- -D warnings -A dead_code`、`cargo fmt --all -- --check`、Rust 边界检查、`git diff --check`、`npm run verify-notes`（523 篇）通过。`npm run test:desktop` 的 193 个前端测试文件共通过 2,428 项、跳过 9 项；其中定向账号 UI、身份面板与桌面外观回归通过 151 项。首次边界检查发现未使用的 Claude 外部依赖，已删除并重建 Cargo.lock 后通过；Claude 既有 proposed 笔记缺少必需章节也已修正。
- 新 Windows 构建包含 `accounts({entry:"desktop",action:"list"})` 主窗口 Tauri action：严格拒绝写入、非 desktop scope 与额度刷新，只把核验后的活动身份投影给本地账号页，避免把身份扩展到远程 HTTP。Windows 原生 `cargo test --locked -p bridge-desktop` 通过 16 项；窗口已启动供用户观察。本轮未启动 Gateway、未登录新 Gateway、未读取或迁移真实账号/凭据、未调用 Codex app-server，也未验证 CC Switch/Magpie 的 app-server 目录读取；macOS 与 Linux GUI 原生验收仍未完成。

## Consequences

当时安装的同进程 Gateway 桌面版本仅作为历史预览证据；其中账号页只读行为及关窗释放 listener 结果不代表当前桌面仍提供服务。当前 Tauri 不承载 Gateway，详见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。新事务保留前版本安装备份，可用于回滚。Windows 原生账号/provider 测试、CC Switch/Magpie 实机 app-server 兼容、macOS/Linux 桌面生命周期以及 Linux GUI smoke 仍未完成；合成测试、Windows 编译和本机安装分别记录，不互相替代。
