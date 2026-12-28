# Agent Note: Windows Rust/Tauri ZCode 链接持久化预览

Status: implemented

## Problem

本机 MID 绑定和 Codex owner preflight 已在 Windows 安装版运行。为了继续替换 Python/Electron 运行链，下一段需要让 Rust/Tauri 保存经本机 MID 核验的 ZCode 官方链接，同时保持无凭据、无 Relay、无 Gateway 的桌面边界。

## Decision

构建并原位替换包含 `zcodeOfficialSaveLink`/`zcodeOfficialReadLink` 的 Windows x64 Rust/Tauri 包。替换前只正常关闭安装目录内的旧 Bridge 进程；不停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。安装包仍不携带 Python、Electron 或 `bridge-gatewayd.exe`。

## Verification

- `cargo test --locked --workspace`：494 passed, 3 ignored；`npm run test:desktop`：2548 passed, 10 skipped。
- `npm run build:windows:rust` 生成新包；安装 EXE SHA-256 为 `6d80c838e11695e425f6fa392d484fed141cc5bfbf998fb6e08c349065459ffc`。
- 替换前关闭旧 Rust/Tauri PID `48292`；事务为 `.local/windows-preview/20261221-135659-097/record.json`。安装后启动 PID `30980`，窗口标题 `Codex Mobile Bridge`，EXE 摘要与清单一致，TCP listener 为 `0`。

## Alternatives considered

- **只保留 parser/MID reader 包** — 不能现场观察链接保存/读取行为，因此重新构建并替换安装版。
- **把链接写回旧 profile** — 会让新旧运行链共享 writer，破坏回滚和资料边界，因此新 Rust 目录写入、旧文件只读候选。

## Consequences

当前安装版可保存和重新验证非秘密 ZCode 官方链接；保存成功不代表账号登录、设备在线或 Relay 连接。Python/Electron ZCode consumer、官方凭据和跨平台真实设备验收仍未完成。
