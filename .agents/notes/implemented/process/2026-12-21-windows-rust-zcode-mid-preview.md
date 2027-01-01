# Agent Note: Windows Rust/Tauri 本机 MID 预览安装

Status: implemented

## Problem

截图中的首页仍可能让用户误以为桌面版提供 Gateway 服务。本次需要把包含 ZCode 本机 MID 受信 reader 的 Rust/Tauri Windows x64 预览原位替换到当前安装目录，方便直接观察修复后的首页，同时不能改变桌面只作本机命令宿主的生命周期边界。

## Decision

保持桌面不运行 Bridge Gateway、不监听 HTTP，也不创建 Bridge 命名管道或 Unix socket；只构建并安装 Rust/Tauri Windows x64 包。替换前仅核验和正常关闭安装目录内的 Bridge 进程，绝不按名称停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。

## Procedure

- 工作树保持在 `refactor/rust-tauri`，先通过 `cargo test --locked --workspace`（493 passed, 3 ignored）、`cargo clippy --offline -p bridge-desktop --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `npm run verify-notes`。
- `npm run build:windows:rust` 生成 `dist/rust-windows/bridge-desktop-windows-x64.zip`；清单中的 Windows EXE SHA-256 为 `fb9c952b5aeb0222c5739af026fd79fd643b060ea120fadf1689bb5cde2b11d6`。
- 替换前只核验并正常关闭旧 Bridge PID `23684`；未停止 Codex App/Gateway、CC Switch、Magpie、SSH/WSL 或任何真实会话。
- 安装事务为 `.local/windows-preview/20261221-131509-862/record.json`，目标仍是 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`。安装后启动 PID `29384`，窗口标题为 `Codex Mobile Bridge`，安装 EXE 摘要与清单完全一致，进程 TCP listener 为 `0`。

## Verification

安装版可供用户观察，首页不再包含“桌面版不运行 Gateway 服务”的提示卡；源码和构建包都不包含该 UI 文案。窗口退出仍会结束整个桌面进程，Linux `bridge-cli` 才是服务入口。

这次现场结果只证明 Rust/Tauri 包的构建、替换、启动和无 listener 边界。没有在真实 ZCode 账号、设备、官方登录或 Relay 上执行操作，也不能证明 Python 运行链已退役或跨平台验收完成。

## Alternatives considered

- **只更新源码或生成 ZIP** — 用户无法观察当前安装版，不能满足直接测试要求，因此执行原位替换。
- **关闭所有相关进程后替换** — 会干扰 Codex 或外部客户端，超出授权范围，因此只关闭已核验的 Bridge PID。

## Consequences

用户现在可以直接观察安装版首页和 Rust/Tauri 生命周期；安装版没有 Gateway listener，窗口退出即整个桌面进程退出。该安装不代表 Linux CLI 服务、官方登录/Relay 或 Python 运行链已经完成迁移。
