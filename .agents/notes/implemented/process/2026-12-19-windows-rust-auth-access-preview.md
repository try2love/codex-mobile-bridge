# Agent Note: Windows Rust 认证状态预览原位更新

Status: implemented

本篇记录 2026-12-19 Windows 独立 `bridge-gatewayd.exe` 预览的历史安装与匿名 HTTP 检查。当前 Tauri 桌面不运行 Gateway，Linux `bridge-cli` 是唯一服务入口；以下打包、启动、认证状态和 listener 数据仅适用于当时安装包，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust Gateway 的认证状态与真实 peer/IP 门禁已经完成，但当前安装目录仍运行前一版设备管理门禁预览。用户需要直接观察 Windows 客户端，不能只留下工作树构建产物。

## Decision

在 Windows x64 上使用 `scripts/package-rust-windows.ps1` 构建当前 Rust/Tauri 桌面、Gateway 和随包 Linux x64 helper，并使用现有事务安装器原位替换 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`。替换前只停止了该安装目录下经核验的 Bridge 桌面进程；未停止 Codex、旧 Python adapter 或真实会话。安装后从可见桌面点击“启动网关”，验证独立 `bridge-gatewayd.exe` 能读取并规范化旧 Rust 认证状态数组；现有独立 profile 的 `autoStart=false` 仍保持不变。

事务记录为 `.local/windows-preview/20261219-061422-626/record.json`，状态为 `installed`，完整旧安装保存在该事务的 `previous-installation`。新 ZIP SHA-256 为 `41898847ed73bcf7d869d7d4c4eb16a9a78583bfccd7c96166c0e45d2c36db37`。安装后 7 个 payload 文件逐项与事务摘要匹配。

## Verification

- 安装目录中运行新的 `Codex Mobile Bridge.exe` PID `29236` 与 `bridge-gatewayd.exe` PID `54992`；Codex/Python 进程未被更新流程命中。
- 可见控制台点击启动后显示“网关运行中”；只读 `GET http://127.0.0.1:8787/api/auth` 返回 HTTP 200，`authStatus=anonymous`、`authenticated=false`、`loginStatus.attemptsRemaining=5`。
- 独立资料目录中的 `auth-state.sqlite3` 仍保留，启动后 `book.autoBlocks` 从旧数组被规范化为对象；真实登录持久化和设备管理 UI 尚未在不输入用户密码的前提下验收。
- 当前过程不证明 CC Switch/Magpie Windows Gateway 端到端兼容；其验收仍需用户在可见 Rust UI 完成登录并通过 Codex owner 核验。

## Alternatives considered

只构建 ZIP 而不替换安装目录无法让用户观察本次认证改动，因此不采用。停止 Codex、Python adapter 或真实会话来绕过安装占用也会扩大授权范围，故只结束已核验的 Bridge 安装进程。

## Consequences

当时用户可直接打开已更新的 Windows Rust/Tauri 预览；旧安装和事务回滚资料仍保留。该预览的 profile 未启用自动启动，桌面启动后 Gateway 需由控制台“启动”或同一 worker 参数启动；未输入密码的情况下，本轮只完成匿名健康检查，不宣称登录或 provider 验收完成。当前 Tauri 桌面不提供该服务启动路径。
