# Agent Note: Rust Gateway 命令终端运行路径

Status: implemented

> 桌面网关拓扑与发行入口已由[桌面网关与原生会话计划](../../proposed/architecture/2027-01-01-rust-desktop-gateway.md)和[运行链切换](../process/2026-12-30-rust-runtime-cutover.md)更新。本篇继续约束共享命令执行器；下述早期桌面无网关和 Python 共存描述记录原实现范围。

## Problem

整体 Python 运行链迁移后，Linux CLI Gateway 仍缺少原版工作台命令终端的 Rust 运行路径。原版终端页面默认先请求 mode=pty，如果服务端只接受命令模式，页面会在回退到命令面板前收到错误。命令执行还需要沿用会话 owner、thread、命令 UUID、内容摘要、登录、CSRF 和项目 cwd 边界，避免未知结果重放或把桌面 Tauri 误当成网关服务。

## Decision

Linux bridge-cli 是持续运行 Rust Gateway 的唯一服务入口。Gateway 在本机 CLI/IDE 项目会话中接入有界命令终端，复用原版终端页面。Linux 本机的 mode=pty 交给[交互终端](../feature/2026-12-28-rust-linux-workbench-pty.md)。mode=command 保留 CommandTerminalPanel 的单条命令语义。其他平台的网关契约测试仍覆盖命令面板回退。

共享执行器位于 `rust/providers/src/terminals/command.rs`，本机 Gateway 和 [SSH 单条命令](../feature/2026-12-29-rust-ssh-command-terminal.md)共用输出、超时、回执及进程组清理。Gateway 包装器只保留登录、入口和终端类型的组装，远端助手没有 HTTP 或桌面依赖。

原版页面已有的 PTY sessionStorage 记录在收到 mode:command 时会被清理，再进入命令面板，避免把旧 PTY 编号当作命令回执继续读取。

命令执行记录绑定登录 owner、thread UUID、命令 UUID 和 SHA-256 内容摘要。同一 UUID 与同一命令只返回已有回执，同一 UUID 绑定不同命令直接拒绝。Gateway 只允许通过既有本机入口、认证会话和项目 cwd 核验的目录执行命令，directory=home 只解析当前 Gateway 用户主目录并核验绝对路径、目录存在和可进入。输出保留最近 256 KiB，命令最多运行 30 分钟，进程停止或网关关闭时终止受管子进程。stdout 和 stderr 均被读取，UTF-8 分片在读块之间保留，游标按已解码字符推进，避免跨块字符替换和输出游标错位。

命令等待任务独占子进程，停止、超时、禁用入口与登录失效都由该任务处理。两个管道关闭前保留原进程组首进程的身份。这样即使 Shell 先退出，后代进程仍持有输出管道，也能在回收前停止原进程组。取消后排空输出最多等待一秒。Windows 桌面仍以本机命令宿主运行。
目录存在性与可进入性只在查询启动信息和启动新命令时核验。已有命令的读取和停止继续核验本机入口、登录 owner、thread 和命令 UUID，不因项目目录被移动或删除而阻断；目录参数仍只接受 project/home。停止等待进程结束后按请求的 after 游标读取剩余输出，复用共享执行器的截断与 reset 契约，不向原版面板重复追加已读日志。

本次落笔前审计了[显式 home 终端决定](../feature/2026-12-08-explicit-home-terminal.md)、[Rust/Python 残留审计](2026-12-24-rust-python-residual-audit.md)和[Tauri 桌面命令宿主决定](2026-12-20-rust-desktop-command-host.md)。前者保留 home 目录的用户选择和权限语义，中者要求旧 Python 模块在所有消费者迁移并验证前继续保留，后者规定桌面不恢复 Gateway 或 HTTP 服务边界。

## Alternatives considered

### 继续让原版 PTY 页面直接调用 Python 终端

这样可以最快保留完整交互终端，但会让 Rust Gateway 继续依赖 Python 运行链，并在 Linux CLI 之外恢复未迁移的执行入口。该方案违反当前 Rust 运行时边界，因此不采用。

### 让 Tauri 桌面内嵌 HTTP Gateway

桌面可以复用同一套 HTTP 页面和终端路由，但会重新引入桌面 listener、服务生命周期和网络暴露，违背桌面仅作本机命令宿主的既有决定，因此不采用。

### 只接受 mode=command 并要求改写原版页面

这会让旧版 TerminalPanel.url() 的首次请求失败，也会把服务端迁移耦合到 UI 资源改写。保留 mode=pty 查询并在响应中声明命令模式，可以让原版页面按现有 fallback 逻辑工作，因此不采用直接拒绝 PTY 查询。

## Consequences

Linux CLI Gateway 现在可以承载不需要交互式 PTY 的本机命令和构建输出，重复提交和未知执行结果不会被自动重放，输出及并发占用保持有界。原版工作台无需换成新页面，项目终端的登录、CSRF、owner 和 cwd 边界继续集中在 Gateway。

持续 Shell、全屏应用与终端控制序列由本机和 SSH 交互终端承载。旧 Python 终端模块仍服务旧版客户端，等各消费者迁移后按残留审计处理。

## Verification
本机命令的三项 HTTP 专项在 Linux 和 macOS 通过，覆盖原有幂等回执、项目目录移动后的读取和停止、拒绝在失效目录启动新命令、非法目录范围、未知命令、关闭本机权限，以及停止后按已读游标返回空增量。macOS 的 Gateway 全目标严格 Clippy 通过。以下整体统计记录早期迁移的验收范围，当前桌面与发行验收由桌面网关计划维护。


- cargo check --locked --offline --workspace --all-targets 通过，cargo test --locked --offline --workspace 为 1094 passed、6 ignored。
- `cargo test --locked -p bridge-providers terminals::command` 通过，覆盖幂等回执、有界输出、进程退出后读取、stdout/stderr 和跨块 UTF-8；`rust_command_terminal_uses_project_boundary_and_idempotent_receipts` 通过，覆盖项目边界、mode=pty 回退、重复命令和服务权限关闭。
- cargo clippy --locked --offline -p bridge-gateway --lib -- -D warnings 在放行基础工作树已有 lint 后通过，rustfmt --edition 2024 --check rust/gateway/src/terminals.rs、cargo fmt --all -- --check、node scripts/check-rust-boundaries.cjs 和 npm run verify-notes 通过。
- Windows x64 cargo test --locked --offline -p bridge-desktop --all-targets 为 126 passed、2 ignored，release build、Rust Windows ZIP 打包以及隔离安装/崩溃恢复/幂等/回滚脚本通过。GitHub disposable runner 专用的两轮真实窗口 smoke 未在已有用户资料的开发机执行，真实 Codex owner 联调仍未执行。
- WSL Debian ext4 的 `scripts/cargo-linux.sh check --locked -p bridge-gateway --all-targets` 与共享执行器回归通过，Linux process group 终止和 CLI Gateway 编译路径得到验证。
- npm run test:desktop 为 2479 passed、11 skipped。Desktop crate 的依赖和资源边界仍无 Gateway、Python、Electron 或 bridge-cli sidecar，Linux CLI Gateway 独立入口未被桌面构建改变。
