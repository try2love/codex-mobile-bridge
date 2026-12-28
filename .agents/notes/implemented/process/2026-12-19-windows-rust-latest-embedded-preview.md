# Agent Note: Windows Rust 最新同进程预览替换

Status: implemented

本篇记录当时 Windows 同进程 Gateway 预览安装与烟测；所有包、PID、HTTP 和关窗事实均为历史证据。当前 Tauri 桌面仅作本机命令宿主，不提供 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

在用户明确允许原位替换已安装 Bridge 的前提下，构建当前工作树的 Windows x64
Rust/Tauri 包并替换安装目录。操作只针对 Bridge 自身；没有结束 Codex、Magpie、
CC Switch、SSH/WSL 目标或真实会话，也没有读取凭据和账号文件。

## Decision

本段记录当时沿用 Windows Rust 预览事务脚本构建和替换唯一安装目录，并保留事务目录中的完整
旧安装备份。桌面包只包含 Tauri EXE、静态资源、许可文档和经过 SHA-256 校验的
Linux x64 `bridge-remote`；不打包独立 Gateway worker、Python 运行时或 Electron
sidecar。该历史安装通过 UI 显式启动同进程 Gateway，不自动触碰 Codex owner；当前版本不再包含此 Gateway。

## Artifacts

- ZIP：`dist/rust-windows/bridge-desktop-windows-x64.zip`
- ZIP SHA-256：`cf37f555cb100a5ba561fe3f7a1f91be31f6048724b921b1438a8e9bdb3c3b62`
- 事务：`.local/windows-preview/20261219-235508-694/record.json`
- 安装目录：`C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`
- 包内容为 Tauri EXE、许可/README 和已摘要校验的 Linux x64 `bridge-remote`；无
  `bridge-gatewayd.exe`、Python 运行时或 Electron sidecar。

## Testing

1. 替换前核对已安装 Bridge PID 与精确 EXE 路径，只结束该 Bridge PID；Codex、
   Magpie 和旧桌面运行时继续存活。
2. 启动新安装 EXE，窗口标题为 `Bridge Rust`，默认不自动启动 Gateway。
3. 通过概览页显式启动 Gateway；`127.0.0.1:8787` listener 的 owner PID 与
   Tauri PID 相同，说明没有独立 Gateway worker。匿名 `GET /api/auth` 返回 HTTP
   200，响应保持未登录且不包含凭据。
4. 通过主窗口关闭请求退出；Bridge 进程退出且 8787 listener 释放，证明桌面
   Gateway 与 UI 同进程、关闭即整体退出。
5. `cargo test --offline --locked -p bridge-cli -p bridge-desktop`：16 项通过；
   `cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和
   `npm run verify-notes` 通过。

## Alternatives considered

只构建 ZIP 而不替换已安装入口，无法证明用户实际运行的是最新同进程实现；因此
在用户授权范围内完成原位事务并保留回滚记录。停止所有 Codex/Magpie 进程来清空
端口会污染真实会话，拒绝；本轮只结束已核验路径下的 Bridge 自身进程。

## Consequences

当时 Windows 安装入口已切到 Rust/Tauri 同进程生命周期，主窗口关闭会同时
结束桌面 Gateway 和 HTTP listener；这是历史 smoke，不代表当前产品行为。当前桌面
生命周期见[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)，
只有 Linux `bridge-cli` 提供 Gateway 服务。事务备份可用于回滚，但托盘退出、macOS/Linux
原生 GUI 和真实登录后的 provider 端到端能力仍需单独验收。

## Limits

本轮未登录 Gateway，未调用 Codex `config/read`/`model/list`，因此 CC Switch/Magpie
只读 provider 端到端兼容仍以合成 fixture 和既有 Magpie HTTP 探针为证据；未声称
账号切换、额度、SSH/WSL 写操作或真实会话验收完成。托盘退出和 macOS/Linux 原生
GUI 仍待平台现场验证。
