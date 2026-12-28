# Agent Note: Windows Rust/Tauri WSL CLI 环境预览安装

Status: implemented

## Problem

Rust `cliAccess` WSL 环境只读发现需要进入用户当前 Windows 安装，才能观察其与既有无 Gateway 生命周期的组合。仅有 Cargo 测试不能证明安装目录已替换到包含该 action 的构建。

## Decision

重新构建 Windows x64 Rust/Tauri 预览包；只对精确安装路径中的旧 Bridge 窗口执行正常关闭，然后使用现有事务安装器覆盖安装。Codex、CC Switch、Magpie、SSH/WSL 和真实会话进程均未停止或修改，事务继续保留旧文件回滚副本。

## Verification

- 构建命令：`npm run build:windows:rust`。
- 安装事务：`.local/windows-preview/20261221-142457-515/record.json`，状态 `installed`。
- 安装后 PID `31016`，路径 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge\Codex Mobile Bridge.exe`，窗口标题 `Codex Mobile Bridge`，进程响应正常。
- 安装 EXE SHA-256 `37a5af22fd3b9666b9e3afac202bf6a14cb9474b2b55631f39de63f621a37ebc` 与构建清单一致；Bridge 自身 TCP listener 数为 `0`。
- 定向 Rust 测试：`wsl_cli_environments_snapshot_preserves_identity_and_running_unknown` 与 `cli_access_rejects_writes_unknown_fields_and_other_providers` 均通过；Desktop Clippy、Rust 边界检查、`git diff --check` 和 Notes 校验通过。

## Alternatives considered

- **只在旧安装上测试** — 无法确认新 `cliAccess` action 已进入实际用户入口。
- **保留旧 Bridge 进程并覆盖文件** — 会造成版本混用和安装器文件占用，因此仅正常关闭精确匹配的 Bridge 进程。
- **为验证而启动 WSL 发行版或账号 worker** — 会违反被动读取和 Rust-only 边界；本次安装验证不唤醒发行版、不读取账号。

## Consequences

当前 Windows 安装包含 WSL Codex 环境只读发现，同时继续保持桌面不运行 Gateway、不监听 HTTP、不使用 Bridge 管理 pipe/socket。该包没有证明 WSL 账号切换、Claude WSL、真实 Codex owner 或 Python/Electron 全链路退役。
