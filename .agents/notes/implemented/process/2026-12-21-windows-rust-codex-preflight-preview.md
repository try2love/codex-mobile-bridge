# Agent Note: Windows Rust/Tauri Codex 预检预览安装

Status: implemented

## Problem

本机 MID reader 预览之后，Tauri 又增加了 `codexPreflight` 和 `codexCatalog` 的 owner admission gate。用户需要直接观察包含两段能力的安装版，同时保持桌面无 Gateway、无 HTTP listener 和无 Bridge 管理 IPC 的边界。

## Decision

重新构建并原位替换 Windows x64 Rust/Tauri 预览。替换前只正常关闭已核验的旧 Bridge 进程；不停止 Codex App/Gateway、CC Switch、Magpie、SSH/WSL 或真实会话。安装包继续只携带 Tauri EXE、静态说明和受管 Linux x64 helper，不携带 Python、Electron 或 `bridge-gatewayd.exe`。

## Verification

- `cargo test --locked -p bridge-desktop`：77 项通过；Clippy、格式、Rust 边界检查及 ZCode/Codex adapter Node 测试通过。
- `npm run build:windows:rust` 生成新包；清单 EXE SHA-256 为 `428029204ceadba94c56996fdeece8627eebfb551822d1534deb94fef3ba842e`。
- 替换前关闭旧 Rust/Tauri PID `29384`；事务为 `.local/windows-preview/20261221-132706-003/record.json`。安装后启动 PID `48292`，窗口标题 `Codex Mobile Bridge`，安装 EXE 摘要与清单一致，TCP listener 为 `0`。

## Alternatives considered

- **只保留上一次 MID reader 安装** — 现场无法观察最新 Codex owner preflight action，因此重新打包。
- **保留旧 Bridge 进程并覆盖文件** — 会产生文件占用和版本混淆，且不符合安装事务的进程身份校验，因此先正常关闭精确 PID。

## Consequences

当前安装版可直接观察首页和本机命令宿主行为；`codexPreflight` 未运行 Codex 时返回 blocked，`codexCatalog` 不会启动 daemon 或回退 Python。该现场包不代表真实 Codex owner ready、CC Switch/Magpie 兼容、ZCode 登录/Relay 或 Python 运行链退役已完成。
